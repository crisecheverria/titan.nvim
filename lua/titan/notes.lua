-- A Space's note: one Markdown file in your notes folder, outside the
-- worktree. You steer the Space's session under `## Steer`; saving sends
-- what changed there. The session keeps `## Plan` and `## Log` in it.
-- Off unless setup({ space_notes = { folder = ... } }).

local Ask = require("titan.ask")
local Client = require("titan.client")
local Config = require("titan.config")
local State = require("titan.state")
local Strip = require("titan.strip")

local N = {}

local STEER = "## Steer"
local notes = {} -- a note's path -> { id = Space id, sent = Steer lines sent,
-- unsent = Steer lines saved with no session running, mtime = when we last wrote it }

local function settings()
  local s = Config.values.space_notes
  return type(s) == "table" and s.folder and s or nil
end

local function space_by(id)
  for _, sp in ipairs(State.spaces) do
    if sp.id == id then
      return sp
    end
  end
end

local function full(path)
  return (vim.fn.fnamemodify(vim.fn.expand(path), ":p"):gsub("/$", ""))
end

local function slug(text)
  return ((text or ""):lower():gsub("[^%w]+", "-"):gsub("^%-+", ""):gsub("%-+$", ""))
end

-- The group a project falls in: the first of `groups` ({ folder, name })
-- whose folder holds it, else "other".
function N.group(project, groups)
  local p = full(project or "")
  for _, g in ipairs(groups or {}) do
    local root = full(g[1])
    if p == root or p:sub(1, #root + 1) == root .. "/" then
      return g[2]
    end
  end
  return "other"
end

-- Where Space `sp`'s note is: folder/group/project-folder/space-name.md.
function N.path(sp, s)
  s = s or settings()
  if not s then
    return nil
  end
  local project = vim.fn.fnamemodify(full(sp.project or sp.checkout or "."), ":t")
  return vim.fs.joinpath(full(s.folder), N.group(sp.project, s.groups), project, slug(sp.name or sp.id) .. ".md")
end

local function ink_id()
  local chars = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
  local out = {}
  for i = 1, 8 do
    local n = math.random(#chars)
    out[i] = chars:sub(n, n)
  end
  return "ink-" .. table.concat(out)
end

-- The new note's lines, with Notas' frontmatter.
function N.template(sp, group)
  local now = os.date("!%Y-%m-%dT%H:%M:%S.000Z")
  local project = vim.fn.fnamemodify(full(sp.project or "."), ":t")
  local tags = { "space", group, project }
  local key = ((sp.name or "") .. " " .. (sp.goal or "")):match("%u[%u%d]+%-%d+")
  if key then
    tags[#tags + 1] = key
  end
  local lines = { "---", "id: " .. ink_id(), ("title: %q"):format("Space: " .. (sp.name or sp.id)), "tags:" }
  for _, t in ipairs(tags) do
    lines[#lines + 1] = "- " .. t
  end
  vim.list_extend(lines, {
    "status: none",
    "pinned: false",
    "created: " .. now,
    "updated: " .. now,
    "---",
    "",
    "## Goal",
    "",
    sp.goal or "",
    "",
    STEER,
    "",
    "",
    "## Plan",
    "",
    "## Log",
    "",
    "## Decisions",
    "",
  })
  return lines
end

-- The lines under `## Steer`, blank ones left out.
function N.steer(lines)
  local out, inside = {}, false
  for _, l in ipairs(lines) do
    if l:match("^## ") then
      inside = l == STEER
    elseif inside and l:match("%S") then
      out[#out + 1] = l
    end
  end
  return out
end

-- The lines of `now` that `before` didn't have, in order.
function N.added(before, now)
  local had = {}
  for _, l in ipairs(before) do
    had[l] = (had[l] or 0) + 1
  end
  local out = {}
  for _, l in ipairs(now) do
    if (had[l] or 0) > 0 then
      had[l] = had[l] - 1
    else
      out[#out + 1] = l
    end
  end
  return out
end

-- What the Space's session is sent: the new steering and the note's rules.
function N.message(path, lines)
  return table.concat({
    ("Steering from your Space note %s (new under ## Steer):"):format(path),
    "",
    table.concat(lines, "\n"),
    "",
    "Keep ## Plan in that note current as a checkbox list, and add a dated entry to ## Log after each change (files, commits, test results). Never edit ## Steer. Results from workers go in the log too, one entry each, naming the worker.",
  }, "\n")
end

local function read(path)
  return vim.uv.fs_stat(path) and vim.fn.readfile(path) or {}
end

local function mtime(path)
  local st = vim.uv.fs_stat(path)
  return st and (st.mtime.sec * 1e9 + st.mtime.nsec) or 0
end

-- Sends the Steer lines added since the last send, if any.
function N.send(path, lines)
  local note = notes[path]
  if not note then
    return
  end
  local now = N.steer(lines)
  local new = N.added(note.sent, now)
  if #new == 0 then
    note.unsent = nil
    return
  end
  local sp = space_by(note.id)
  if not sp or not sp.agent then
    note.unsent = new
    return vim.notify("Titan: the Space's session isn't running; the steering goes when you save after it runs", vim.log.levels.WARN)
  end
  note.sent, note.unsent = now, nil
  Client:request({ op = "queue", session = sp.agent, text = N.message(path, new) })
  vim.notify(("Titan: %d steering line%s sent to %s"):format(#new, #new == 1 and "" or "s", sp.name or sp.id))
end

local function mark_new(note)
  State.notes_new[note.id] = true
  Strip.refresh()
end

local function seen(note)
  if State.notes_new[note.id] then
    State.notes_new[note.id] = nil
    Strip.refresh()
  end
end

-- Follows the file (through its folder, so a save that replaces it is seen
-- too): when the session writes it, an unchanged buffer is read
-- again, and the Space is marked until you look at the note.
local function follow(path, note)
  if note.watch then
    return
  end
  note.watch = vim.uv.new_fs_event()
  local name = vim.fs.basename(path)
  note.watch:start(vim.fs.dirname(path), {}, vim.schedule_wrap(function(_, file)
    if (file and file ~= name) or mtime(path) == note.mtime then
      return
    end
    note.mtime = mtime(path)
    local buf = vim.fn.bufnr(path)
    if buf > 0 and vim.api.nvim_buf_is_loaded(buf) and not vim.bo[buf].modified then
      vim.cmd("checktime " .. buf)
    end
    if buf <= 0 or #vim.fn.win_findbuf(buf) == 0 or vim.api.nvim_win_get_buf(0) ~= buf then
      mark_new(note)
    end
  end))
end

local group = vim.api.nvim_create_augroup("TitanNotes", { clear = true })

local function attach(path, id)
  local note = notes[path] or { id = id, sent = N.steer(read(path)), mtime = mtime(path) }
  notes[path] = note
  follow(path, note)
  local buf = vim.fn.bufnr(path)
  if vim.b[buf].titan_note then
    return
  end
  vim.b[buf].titan_note = id
  vim.bo[buf].autoread = true
  vim.api.nvim_create_autocmd("BufWritePost", {
    group = group,
    buffer = buf,
    callback = function()
      note.mtime = mtime(path)
      N.send(path, vim.api.nvim_buf_get_lines(buf, 0, -1, false))
    end,
  })
  vim.api.nvim_create_autocmd("BufReadPost", {
    group = group,
    buffer = buf,
    callback = function()
      -- What is there now isn't news, but for what still waits to go.
      note.sent = N.added(note.unsent or {}, N.steer(vim.api.nvim_buf_get_lines(buf, 0, -1, false)))
    end,
  })
  vim.api.nvim_create_autocmd("BufEnter", {
    group = group,
    buffer = buf,
    callback = function()
      seen(note)
    end,
  })
end

-- The note of Space `sp`, made from the template when there's none.
function N.ensure(sp)
  local s = settings()
  local path = N.path(sp, s)
  if path and not vim.uv.fs_stat(path) then
    vim.fn.mkdir(vim.fs.dirname(path), "p")
    vim.fn.writefile(N.template(sp, N.group(sp.project, s.groups)), path)
  end
  return path
end

-- :Titan note: Space `id`'s note (the one in view, else one picked) in a
-- split beside you.
function N.open(id)
  if not settings() then
    return vim.notify("Titan: Space notes are off; setup({ space_notes = { folder = ... } }) turns them on", vim.log.levels.WARN)
  end
  if not id or id == "" then
    local sp = Strip.in_view()
    if sp then
      return N.open(sp.id)
    end
    if #State.spaces == 0 then
      return vim.notify("Titan: no Spaces yet. :Titan space makes one.")
    end
    return Ask.choose(State.spaces, Ask.list_opts({
      prompt = "Titan · Which Space's note?",
      format_item = function(sp)
        return ("%s  ·  %s"):format(sp.name or sp.id, sp.goal or "")
      end,
    }), function(sp)
      if sp then
        N.open(sp.id)
      end
    end)
  end
  local sp = space_by(id)
  if not sp then
    return vim.notify("Titan: no such Space", vim.log.levels.ERROR)
  end
  local path = N.ensure(sp)
  local shown = vim.fn.win_findbuf(vim.fn.bufnr(path))
  if #shown > 0 then
    vim.api.nvim_set_current_win(shown[1])
  else
    vim.cmd("vsplit " .. vim.fn.fnameescape(path))
  end
  attach(path, id)
  seen(notes[path])
end

-- A new Space's note, made as soon as titand lists the Space.
function N.made(sp)
  if settings() and sp and sp.project then
    N.ensure(sp)
  end
end

return N
