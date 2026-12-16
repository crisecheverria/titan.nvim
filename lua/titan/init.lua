-- Titan in Neovim: titand's sessions, their feeds, and what needs you.
--
--   :Titan               the session list (needs you first, then news)
--   :Titan new [dir]     a new session in dir; without one, asks which folder
--   :Titan next          the next session that needs you or has news
--   :Titan end           end the session in view
--   :Titan model [m]     the model of the session in view (fable, opus, sonnet, haiku)
--   :Titan effort [e]    its effort (low, medium, high, xhigh, max)
--   :Titan mode [m]      its permission mode (manual, acceptEdits, auto, bypassPermissions)
--   :Titan export        the conversation in view as Markdown, in a buffer to :w
--   :Titan copy          the same, to the clipboard
--   :Titan share         a cleaned copy to give someone (secrets, emails, home hidden)
--   :Titan continue file a new session carrying on from a shared copy
--   :Titan inbox         everything that needs you, answered in place
--   :Titan close         close the feed in view (the session goes on)
--   :tab Titan, :vert Titan ...   open the session in a new tab or split
--   :Titan stats         how late the feed in view draws
--   :Titan spaces        the Spaces: open one's session, or its board
--   :Titan space         a new Space: name, goal, project folder
--   :Titan space delete  a Space no longer used, out of the list
--   :Titan board         where the work stands in the Space in view
--   :Titan browse [url]  opens url (or the one under the cursor) in your browser
--   :Titan tools         mddog's reader and neorex, pinned: installs them, says where
--   :Titan restart       ends titand and starts the build on disk; sessions keep running
--
-- require("titan").statusline() gives "⚑ 2 · ● 1 · … 3" (need you · have
-- news · working); require("titan").counts() gives the three numbers.
-- titand is started when nothing answers on its socket.

local M = {}

local uv = vim.uv
local Feed = require("titan.feed")

-- The plugin's own folder. Installed from its repository, it holds
-- titand's sources too, which `:Titan build` builds there.
local ROOT = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h:h")

-- How :Titan build builds titand: in this plugin's own folder, as
-- published; nil when there's nothing to build from.
local function buildable()
  if vim.fn.filereadable(ROOT .. "/Cargo.toml") == 1 and vim.fn.isdirectory(ROOT .. "/crates/titand") == 1 then
    return { cwd = ROOT, cmd = { "cargo", "build", "--release" } }
  end
end

-- titand as built in this plugin's own folder (`:Titan build`, or a plugin
-- manager's build step), else the one on the PATH.
local function default_cmd()
  for _, profile in ipairs({ "release", "debug" }) do
    local built = ROOT .. "/target/" .. profile .. "/titand"
    if vim.fn.executable(built) == 1 then
      return { built }
    end
  end
  return { "titand" }
end

M.config = {
  -- titand's socket; nil: titand's default.
  socket = nil,
  -- How to start titand when it isn't running; nil: don't.
  cmd = default_cmd(),
  frame_ms = 16,
  -- Notices for sessions you aren't looking at.
  notify = true,
  -- Opening a session puts its feed and prompt in the session's folder:
  -- only them on Neovim 0.13 (:bcd), the whole tab before (:tcd). "tab":
  -- the whole tab always. false: neither.
  follow_folder = true,
  -- Pictures a tool hands back (a screenshot, a PNG Claude reads), drawn in
  -- the feed this many rows tall: Neovim 0.13 in a terminal that shows
  -- pictures (kitty, Ghostty, Rex). false: only a row saying where it is.
  pictures = 12,
  -- The feed's Markdown drawn by Titan when no Markdown plugin draws it
  -- (render-markdown.nvim draws it when loaded): headings, code, bullets,
  -- quotes, rules, tables, checkboxes and callouts. "titan": Titan's even
  -- when a Markdown plugin is loaded, which then draws only your other
  -- Markdown. false: only Neovim's own highlighting.
  markdown = true,
  -- R in the feed (:Titan read): the reply, or the whole conversation, in
  -- this reader beside Neovim (tmux, Rex, kitty or WezTerm). mddog's `mdd`
  -- draws real heading sizes, tables, diagrams and math. false: none.
  reader = "mdd",
  -- The reader shows the whole conversation, since the last /clear, and
  -- keeps it whole as replies come; false: R on a reply shows that reply,
  -- and the reader follows one reply at a time. nil: whole under neorex
  -- (Rex panes) unless view = "feed", one reply elsewhere.
  reader_whole = nil,
  -- Under neorex (https://github.com/alexrlocke/neorex), Neovim's windows
  -- are Rex panes and it has one tab page: a change Claude asks to make
  -- opens in panes beside the feed instead of a tab (so do :tab Titan and
  -- :Titan share), and session lists show
  -- each row's folder and state in Rex's palette. Pictures aren't drawn
  -- under neorex, whatever this says. Only when neorex runs
  -- this Neovim (vim.g.neorex); in kitty, or Neovim alone in Rex, nothing
  -- changes. false: never.
  neorex = true,
  -- Under neorex, a session's pane shows its conversation in mddog, the
  -- prompt a Neovim pane under it. "feed": the feed, in Neovim, as
  -- everywhere else (R still opens mddog beside it).
  view = "mddog",
  -- mddog's reader (mdd) and neorex, at the versions titan.nvim pins,
  -- downloaded into stdpath("data")/titan/tools when missing (at startup,
  -- or :Titan tools, which also says where they are). The reader uses this mdd
  -- before one on the PATH. false: never downloaded; the PATH's are used.
  tools = true,
  -- Files dropped on the prompt are attached to the next message, not typed
  -- as paths: a picture as one Claude sees, the rest for it to read. They
  -- show above the prompt and in its bar; <M-x> removes them. false: pasted as text.
  drops = true,
  -- What :Titan and :Titan spaces add to vim.ui.select's options, to open
  -- their lists as your picker should. nil: with Snacks, your own picker
  -- layout, whole (as Snacks.picker.files opens), not its small one for
  -- choices; other pickers as they are.
  lists = nil,
  -- An edit Claude asks to make opens before and after in a tab of its own,
  -- where a, A and d answer it.
  auto_diff = true,
  -- How a question is put to you: (prompt, choices, done(choice)).
  ask = function(prompt, choices, done)
    vim.ui.select(choices, {
      prompt = prompt,
      format_item = function(c)
        return c.label
      end,
    }, done)
  end,
}

local C = {
  pipe = nil,
  connecting = false,
  partial = "",
  sessions = {}, -- the last list titand sent
  spaces = {}, -- the last Spaces list titand sent
  feeds = {}, -- key -> Feed, for the sessions opened here
  waiting = {}, -- req -> callback
  next_req = 0,
  outbox = {}, -- lines to send once connected
}

local function default_socket()
  if vim.env.TITAND_SOCKET and vim.env.TITAND_SOCKET ~= "" then
    return vim.env.TITAND_SOCKET
  end
  local support = vim.env.TITAN_GPUI_SUPPORT_DIR
  if not support or support == "" then
    support = vim.fn.has("mac") == 1 and vim.fn.expand("~/Library/Application Support/Titan GPUI")
      or ((vim.env.XDG_DATA_HOME or vim.fn.expand("~/.local/share")) .. "/titan-gpui")
  end
  return support .. "/titand.sock"
end

local function socket()
  return M.config.socket or default_socket()
end

-- The client the feeds talk through.
function C:request(op, callback)
  if callback then
    self.next_req = self.next_req + 1
    op.req = self.next_req
    self.waiting[op.req] = callback
  end
  local line = vim.json.encode(op) .. "\n"
  if self.pipe and not self.connecting then
    self.pipe:write(line)
  else
    self.outbox[#self.outbox + 1] = line
    M.connect()
  end
end

function C:closed(key)
  self.feeds[key] = nil
  self:request({ op = "close_view", session = key })
end

local function by_key(key)
  for _, s in ipairs(C.sessions) do
    if s.key == key then
      return s
    end
  end
end

local function shown_keys()
  local shown = {}
  for key, feed in pairs(C.feeds) do
    if #vim.fn.win_findbuf(feed.buf) > 0 then
      shown[key] = true
    end
  end
  return shown
end

local function on_event(m)
  -- worker_notify: the session says the person should know now.
  if m.event == "notify" then
    return vim.notify(("Titan · %s: %s"):format(m.title or "?", m.text or ""), vim.log.levels.WARN)
  end
  local shown = shown_keys()
  if m.event == "turn_ended" and shown[m.session] then
    C:request({ op = "seen", session = m.session })
  end
  if not M.config.notify or shown[m.session] then
    return
  end
  if m.event == "waiting" then
    vim.notify(("Titan · %s needs you: %s"):format(m.title or "?", m.text or ""), vim.log.levels.WARN)
  elseif m.event == "turn_ended" then
    vim.notify(("Titan · %s finished (%s)"):format(m.title or "?", m.text or ""))
  end
end

-- A session asks to run a command in a new pane, or to type into one.
local asking = {}
local function on_ask(m)
  if asking[m.ask] then
    return
  end
  asking[m.ask] = true
  local choices = {
    { key = "once", label = "Allow once" },
    { key = "pane", label = "Allow in this pane (don't ask again there)" },
    { key = "deny", label = "Deny" },
  }
  vim.schedule(function()
    M.config.ask(("Titan · %s"):format(m.text or "?"), choices, function(choice)
      asking[m.ask] = nil
      C:request({ op = "answer", ask = m.ask, answer = choice and choice.key or "deny" })
    end)
  end)
end

local function on_line(m)
  local t = m.type
  if m.session and C.feeds[m.session] and (t == "reset" or t == "append" or t == "update" or t == "stream" or t == "stream_set" or t == "status") then
    C.feeds[m.session]:receive(m)
  elseif t == "sessions" then
    C.sessions = m.sessions
    vim.schedule(M.follow_open)
    vim.cmd("redrawstatus")
    M.inbox_refresh()
    M.workers_draw()
  elseif t == "hello" then
    if C.restarting then
      C.restarting = false
      vim.notify("Titan: titand restarted")
    end
  elseif t == "spaces" then
    C.spaces = m.spaces
  elseif t == "event" then
    on_event(m)
  elseif t == "ask" then
    on_ask(m)
    M.inbox_refresh()
  elseif t == "show" then
    -- A notification was clicked: Rex brought this Neovim forward.
    M.open(m.session)
  elseif t == "error" then
    vim.notify("Titan: " .. (m.error or "?"), vim.log.levels.ERROR)
  end
  if m.req and C.waiting[m.req] then
    local cb = C.waiting[m.req]
    C.waiting[m.req] = nil
    cb(m)
  end
end

local function on_data(chunk)
  C.partial = C.partial .. chunk
  local lines = {}
  while true do
    local nl = C.partial:find("\n", 1, true)
    if not nl then
      break
    end
    local ok, m = pcall(vim.json.decode, C.partial:sub(1, nl - 1), { luanil = { object = true, array = true } })
    C.partial = C.partial:sub(nl + 1)
    if ok then
      lines[#lines + 1] = m
    end
  end
  if #lines > 0 then
    vim.schedule(function()
      for _, m in ipairs(lines) do
        on_line(m)
      end
    end)
  end
end

local function lost()
  C.pipe = nil
  C.connecting = false
  C.waiting = {}
  vim.schedule(function()
    if C.restarting then
      -- It ended as asked: start the one on disk and come back to it.
      return M.connect()
    end
    vim.notify("Titan: lost titand", vim.log.levels.WARN)
  end)
end

-- How often a titand just started is tried before giving up, and how long
-- between tries: a debug build with many sessions takes a moment to listen.
local TRIES, TRY_MS = 20, 250

-- `tries`: how many times a titand this started has been tried so far.
function M.connect(tries)
  if C.pipe or C.connecting then
    return
  end
  C.connecting = true
  local pipe = uv.new_pipe(false)
  pipe:connect(socket(), function(err)
    if err then
      pipe:close()
      C.connecting = false
      vim.schedule(function()
        if not tries and M.config.cmd and vim.fn.executable(M.config.cmd[1]) == 0 and buildable() then
          -- Never built: build it here, then start it.
          return M.build(function()
            M.connect()
          end)
        elseif not tries and M.config.cmd then
          -- Not running: start it, and try again once it listens.
          local ok = pcall(vim.system, M.config.cmd, { detach = true })
          if not ok then
            C.restarting = false
            return vim.notify("Titan: couldn't start " .. table.concat(M.config.cmd, " "), vim.log.levels.ERROR)
          end
          vim.defer_fn(function()
            M.connect(1)
          end, TRY_MS)
        elseif (tries or 0) < TRIES then
          -- Starting, or started by something else: try again for a while.
          vim.defer_fn(function()
            M.connect((tries or 0) + 1)
          end, TRY_MS)
        else
          C.restarting = false
          vim.notify("Titan: titand doesn't answer on " .. socket() .. ": " .. err, vim.log.levels.ERROR)
        end
      end)
      return
    end
    C.pipe = pipe
    C.connecting = false
    -- New panes open in Rex beside this Neovim, and notifications wait
    -- while it has the focus.
    -- (os.getenv, not vim.env: this runs in a fast event.)
    local block, pane = os.getenv("REX_BLOCK"), os.getenv("TMUX_PANE")
    if (block and block ~= "") or (pane and pane ~= "") then
      pipe:write(vim.json.encode({ op = "here", rex_block = block, tmux_pane = pane }) .. "\n")
    end
    local focus = { op = "focus", focused = true, rex_block = block, tmux_pane = pane }
    pipe:write(vim.json.encode(focus) .. "\n")
    for _, line in ipairs(C.outbox) do
      pipe:write(line)
    end
    C.outbox = {}
    -- Feeds open from before a lost connection come back.
    for key in pairs(C.feeds) do
      pipe:write(vim.json.encode({ op = "open", session = key }) .. "\n")
    end
    pipe:read_start(function(rerr, chunk)
      if rerr or not chunk then
        pipe:close()
        return lost()
      end
      on_data(chunk)
    end)
  end)
end

-- Whether neorex runs this Neovim (its windows are Rex panes), and the
-- neorex settings are on.
function M.neorex()
  return M.config.neorex ~= false and vim.g.neorex == true
end

-- vim.ui.select's options for a list of sessions or Spaces: `lists`, else
-- for Snacks, its own picker layout without a preview, every row of it.
local function list_opts(opts)
  local extra = M.config.lists
  if extra == nil and package.loaded.snacks and _G.Snacks and Snacks.picker then
    local ok, preset = pcall(function()
      return Snacks.picker.config.get({}).layout.preset
    end)
    extra = { snacks = { layout = { preset = (ok and preset) or "default", preview = false, config = function() end } } }
  end
  return vim.tbl_extend("force", opts, extra or {})
end

-- :Titan build: builds titand, titan-mcp and titan-agentd in the plugin's
-- folder (`cargo build --release`), as when it's first used; after an
-- update, then :Titan restart. `done` runs once it's built.
local building
function M.build(done)
  local how = buildable()
  if not how then
    return vim.notify("Titan: this copy of the plugin has no titand sources to build", vim.log.levels.ERROR)
  end
  if vim.fn.executable("cargo") == 0 then
    return vim.notify("Titan: building titand needs Rust's cargo: https://rustup.rs", vim.log.levels.ERROR)
  end
  if building then
    building[#building + 1] = done
    return
  end
  building = { done }
  -- On Neovim 0.12+ the build is one progress message that says which
  -- crate cargo compiles; older ones get a notice at the start and the end.
  local shown = vim.fn.has("nvim-0.12") == 1
  local id
  local function progress(status, text)
    if shown then
      shown, id = pcall(vim.api.nvim_echo, { { text } }, status ~= "running",
        { kind = "progress", id = id, source = "titan", title = "titand", status = status })
    end
    return shown
  end
  local said_how = ("building (%s); the first build takes a few minutes…"):format(table.concat(how.cmd, " "))
  if not progress("running", said_how) then
    vim.notify("Titan: titand " .. said_how)
  end
  local said, partial = {}, ""
  local function heard(_, data)
    if not data then
      return
    end
    local lines = vim.split(partial .. data, "\n", { plain = true })
    partial = table.remove(lines)
    for _, line in ipairs(lines) do
      said[#said + 1] = line
      local crate = line:match("^%s*Compiling (%S+ v%S+)")
      if crate then
        vim.schedule(function() progress("running", "compiling " .. crate) end)
      end
    end
  end
  vim.system(how.cmd, { cwd = how.cwd, text = true, stderr = heard }, function(r)
    vim.schedule(function()
      local waiting = building
      building = nil
      said[#said + 1] = partial
      if r.code ~= 0 then
        progress("failed", "didn't build")
        local tail = table.concat(vim.list_slice(said, math.max(1, #said - 5)), "\n")
        return vim.notify("Titan: titand didn't build:\n" .. vim.trim(tail), vim.log.levels.ERROR)
      end
      if M.config.cmd and M.config.cmd[1] == "titand" then
        M.config.cmd = default_cmd()
      end
      local built = C.pipe and "built; :Titan restart starts it" or "built"
      if not progress("success", built) then
        vim.notify("Titan: titand " .. built)
      end
      for _, f in ipairs(waiting) do
        if f then
          f()
        end
      end
    end)
  end)
end

-- mddog's reader and neorex at their pinned versions (tools.lua), each
-- downloaded unless it's there. `say`: tell what's installed, even when
-- nothing changed; else only a download or a failure is told.
function M.tools(say)
  local Tools = require("titan.tools")
  if M.config.tools == false then
    return vim.notify("Titan: tools = false: titan.nvim downloads nothing; the PATH's mdd and neorex are used")
  end
  local missing = vim.tbl_filter(function(name) return not Tools.current(name) end, vim.tbl_keys(Tools.pins))
  if #missing > 0 then
    table.sort(missing)
    vim.notify("Titan: downloading " .. table.concat(missing, " and ") .. "…")
  end
  Tools.install(function(errors)
    if #errors > 0 then
      return vim.notify("Titan: " .. table.concat(errors, "\n"), vim.log.levels.WARN)
    end
    if say or #missing > 0 then
      vim.notify("Titan:\n" .. Tools.describe())
    end
  end)
end

-- :Titan restart: titand ends and the one on disk is started, as after a
-- rebuild. Its sessions keep running in titan-agentd meanwhile, and the
-- feeds open here come back. A titand from before `quit` says it can't.
function M.restart()
  if not M.config.cmd then
    return vim.notify("Titan: nothing to start titand with (setup's cmd)", vim.log.levels.ERROR)
  end
  C.restarting = true
  C:request({ op = "quit" }, function(m)
    if m.type == "error" then
      C.restarting = false
      vim.notify("Titan: this titand is older than :Titan restart. Stop it once with `pkill -x titand`; the next :Titan starts the new one.", vim.log.levels.WARN)
    end
  end)
end

-- Puts the feed and its prompt in the session's folder, so file links,
-- :!git, pickers and the statusline there speak of the project Claude
-- works in. With :bcd (Neovim 0.13) only those two buffers move, and the
-- tab's other windows keep their folder; before, the whole tab moves.
-- Other tabs keep their own folder.
local function follow(feed, cwd)
  local how = M.config.follow_folder
  if not how or not cwd or cwd == "" or vim.fn.isdirectory(cwd) == 0 then
    return
  end
  if how ~= "tab" and vim.fn.exists(":bcd") == 2 then
    local want = vim.fn.fnamemodify(cwd, ":p")
    for _, b in ipairs({ feed.buf, feed.prompt }) do
      -- Its own, even when the tab's is the same: a :tcd! later keeps it.
      if vim.api.nvim_buf_is_valid(b) and (vim.fn.haslocaldir(-1, -1, b) ~= 1 or vim.fn.fnamemodify(vim.fn.getcwd(-1, -1, b), ":p") ~= want) then
        vim.api.nvim_buf_call(b, function() vim.cmd.bcd(vim.fn.fnameescape(cwd)) end)
      end
    end
    feed.followed = true
    return
  end
  if vim.fn.fnamemodify(vim.fn.getcwd(-1, 0), ":p") == vim.fn.fnamemodify(cwd, ":p") then
    return
  end
  vim.cmd.tcd(vim.fn.fnameescape(cwd))
  vim.notify("Titan: this tab is now in " .. vim.fn.fnamemodify(cwd, ":~"))
end

-- Feeds opened before titand's list had their session (brought back by
-- :restart or a session file, before titand answered): their session's
-- folder once it has. With :bcd only; a tab's folder came back with the
-- session file.
function M.follow_open()
  if not M.config.follow_folder or M.config.follow_folder == "tab" or vim.fn.exists(":bcd") ~= 2 then
    return
  end
  for key, feed in pairs(C.feeds) do
    local s = not feed.followed and by_key(key)
    if s and s.cwd then
      follow(feed, s.cwd)
    end
  end
end

-- Opens session `key`'s feed in the current window. `cwd`: the session's
-- folder, when the list doesn't have the session yet.
-- `opts.here`: in the current window, a place made for it; a session
-- already in view is gone to instead.
function M.open(key, cwd, opts)
  local feed = C.feeds[key]
  local s = by_key(key)
  if not feed then
    feed = Feed.new(C, key, s and s.title, M.config.frame_ms)
    C.feeds[key] = feed
    C:request({ op = "open", session = key })
  end
  feed.cwd = (s and s.cwd) or cwd or feed.cwd
  local shown = vim.fn.win_findbuf(feed.buf)
  if opts and opts.here and #shown > 0 then
    vim.api.nvim_set_current_win(shown[1])
    return feed:focus_prompt()
  end
  feed:show(opts)
  follow(feed, s and s.cwd or cwd)
end

-- A new session in `dir`; without one, asks which folder (Neovim's to start
-- with, so Enter keeps it; Esc starts nothing).
function M.new(dir)
  if not dir or dir == "" then
    return vim.ui.input({ prompt = "Titan: new session in ", default = vim.fn.fnamemodify(vim.fn.getcwd(), ":~") .. "/", completion = "dir" }, function(folder)
      if folder and folder ~= "" then
        M.new(folder)
      end
    end)
  end
  local cwd = vim.fn.fnamemodify(vim.fn.expand(dir), ":p"):gsub("/$", "")
  if vim.fn.isdirectory(cwd) == 0 then
    return vim.notify("Titan: no folder " .. vim.fn.fnamemodify(cwd, ":~"), vim.log.levels.ERROR)
  end
  C:request({ op = "new", cwd = cwd }, function(m)
    if m.type == "created" then
      M.open(m.session, cwd)
    end
  end)
end

-- Sessions in the order they matter: waiting on you, news, then newest;
-- each one's workers right under it.
local function ranked()
  local function rank(s)
    return s.needs_you and 0 or s.unseen and 1 or 2
  end
  local function before(a, b)
    if rank(a) ~= rank(b) then
      return rank(a) < rank(b)
    end
    return (a.updated or 0) > (b.updated or 0)
  end
  local keys, tops, kids = {}, {}, {}
  for _, s in ipairs(C.sessions) do
    keys[s.key] = true
  end
  for _, s in ipairs(vim.deepcopy(C.sessions)) do
    if s.parent and keys[s.parent] then
      kids[s.parent] = kids[s.parent] or {}
      table.insert(kids[s.parent], s)
    else
      tops[#tops + 1] = s
    end
  end
  table.sort(tops, before)
  local list = {}
  local function add(s, depth)
    s.depth = depth
    list[#list + 1] = s
    local mine = kids[s.key] or {}
    table.sort(mine, before)
    for _, k in ipairs(mine) do
      add(k, depth + 1)
    end
  end
  for _, s in ipairs(tops) do
    add(s, 0)
  end
  return list
end

-- A list of titan.nvim's (sessions, Spaces): under neorex in Rex's palette,
-- with `opts.rex`'s title, subtitle and detail, whatever vim.ui.select is
-- set to; else vim.ui.select, your usual picker.
local function choose(items, opts, done)
  local ok, ui = false, nil
  if M.neorex() then
    ok, ui = pcall(require, "neorex.ui")
  end
  if ok and type(ui) == "table" and ui.select then
    return ui.select(items, opts, done)
  end
  vim.ui.select(items, opts, done)
end

local function label(s)
  local mark = s.needs_you and "⚑" or s.unseen and "●" or s.state == "working" and "…" or " "
  local where = s.cwd and vim.fn.fnamemodify(s.cwd, ":~") or ""
  local state = s.needs_you and ("needs you" .. (s.why and (": " .. s.why) or "")) or s.state
  local indent = string.rep("  ", s.depth or 0) .. ((s.depth or 0) > 0 and "↳ " or "")
  return ("%s %s%s  ·  %s  ·  %s"):format(mark, indent, s.title or s.key, state, where)
end

-- `done()` runs once a session is opened from the list, or it is closed;
-- `how` goes to M.open.
function M.pick(done, how)
  done = done or function() end
  local list = ranked()
  if #list == 0 then
    vim.notify("Titan: no sessions yet. :Titan new starts one.")
    return done()
  end
  local opts = list_opts({ prompt = "Titan sessions", format_item = label })
  if M.neorex() then
    -- Rex's palette: the title on top, the folder under it, the state at
    -- the far end. Other pickers ignore it.
    opts.rex = {
      title = function(s)
        local mark = s.needs_you and "⚑ " or s.unseen and "● " or ""
        return mark .. string.rep("  ", s.depth or 0) .. ((s.depth or 0) > 0 and "↳ " or "") .. (s.title or s.key)
      end,
      subtitle = function(s)
        return s.cwd and vim.fn.fnamemodify(s.cwd, ":~") or nil
      end,
      detail = function(s)
        return s.needs_you and "needs you" or s.state
      end,
    }
  end
  choose(list, opts, function(s)
    if s then
      M.open(s.key, nil, how)
    end
    done()
  end)
end

function M.next()
  local shown = shown_keys()
  for _, s in ipairs(ranked()) do
    if (s.needs_you or s.unseen) and not shown[s.key] then
      return M.open(s.key)
    end
  end
  vim.notify("Titan: nothing needs you")
end

local function current_feed()
  local buf = vim.api.nvim_get_current_buf()
  for _, feed in pairs(C.feeds) do
    if feed.buf == buf or feed.prompt == buf then
      return feed
    end
  end
end

-- Sets a setting of the session in view: `value`, else one picked.
local settings = {
  model = { "fable", "opus", "sonnet", "haiku" },
  effort = { "low", "medium", "high", "xhigh", "max" },
  mode = { "manual", "acceptEdits", "auto", "bypassPermissions" },
}

function M.set(op, value)
  local feed = current_feed()
  if not feed then
    return vim.notify("Titan: no session in view")
  end
  local function apply(v)
    if v and v ~= "" then
      C:request({ op = op, session = feed.key, [op] = v })
    end
  end
  if value and value ~= "" then
    return apply(value)
  end
  vim.ui.select(settings[op], { prompt = "Titan · " .. op }, apply)
end

-- Renames the session in view: to `title`, else to what you type.
function M.rename(title)
  local feed = current_feed()
  if not feed then
    return vim.notify("Titan: no session in view")
  end
  local function apply(t)
    t = vim.trim(t or "")
    if t ~= "" then
      C:request({ op = "rename", session = feed.key, title = t })
    end
  end
  if title and vim.trim(title) ~= "" then
    return apply(title)
  end
  vim.ui.input({ prompt = "Rename session: ", default = (feed.status or {}).title or "" }, apply)
end

-- The conversation in view as Markdown: in a buffer (`how` "export" or
-- "share", the cleaned copy), or on the clipboard ("copy").
function M.export(how)
  local feed = current_feed()
  if not feed then
    return vim.notify("Titan: no session in view")
  end
  C:request({ op = "export", session = feed.key, shared = how == "share" }, function(m)
    if m.type ~= "export" then
      return vim.notify("Titan: " .. (m.error or "couldn't export"), vim.log.levels.ERROR)
    end
    if how == "copy" then
      vim.fn.setreg("+", m.text)
      return vim.notify("Titan: copied the conversation")
    end
    -- In a tab of its own; under neorex (one tab page) a pane beside.
    vim.cmd(M.neorex() and "botright vnew" or "tabnew")
    local buf = vim.api.nvim_get_current_buf()
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, vim.split(m.text, "\n", { plain = true }))
    vim.bo[buf].filetype = "markdown"
    vim.bo[buf].modified = false
    local name = (m.title or "session"):gsub("[^%w%-_ ]", ""):gsub("%s+", "-")
    vim.api.nvim_buf_set_name(buf, vim.fn.getcwd() .. "/" .. name .. (how == "share" and "-shared" or "") .. ".md")
    vim.bo[buf].modified = true
    if how == "share" then
      vim.notify(("Titan: a cleaned copy (%d things hidden). Read it before you give it to anyone, then :w"):format(m.hidden or 0))
    else
      vim.notify("Titan: :w to save it")
    end
  end)
end

-- The whole conversation of session `key`, as Markdown, to `done(text)`.
-- With its pictures as images: attached, handed back by a tool, or a path
-- typed in a message.
local function whole_conversation(key, done)
  C:request({ op = "export", session = key, pictures = true }, function(m)
    if m.type ~= "export" then
      return vim.notify("Titan: " .. (m.error or "couldn't export"), vim.log.levels.ERROR)
    end
    done(require("titan.reader").typed_pictures(m.text))
  end)
end

-- Whether the reader keeps the whole conversation: `reader_whole`, else
-- under neorex, where mddog shows the session (not with view = "feed":
-- the feed is there, and R reads the reply under the cursor).
local function reader_whole()
  local w = M.config.reader_whole
  if w == nil then
    return vim.g.neorex == true and M.config.view ~= "feed"
  end
  return w == true
end
M._reader_whole = reader_whole

-- The reply under the cursor in the feed, else the whole conversation, in
-- the reader beside Neovim (reader.lua); with reader_whole, always the
-- whole conversation.
function M.read()
  local feed = current_feed()
  if not feed then
    return vim.notify("Titan: no session in view")
  end
  local Reader = require("titan.reader")
  Reader.whole = reader_whole()
  Reader.fetch = whole_conversation
  Reader.current = feed.key
  if not Reader.whole and vim.api.nvim_get_current_buf() == feed.buf then
    local b = feed:block_at_cursor()
    if b and b.item.kind == "assistant" and vim.trim(b.item.text or "") ~= "" then
      return Reader.show(b.item.text)
    end
  end
  whole_conversation(feed.key, Reader.show)
end

-- A new session carrying on from a shared copy: its first message in the
-- prompt, unsent, since someone else wrote what it points to.
function M.continue_shared(path)
  if not path or path == "" then
    return vim.notify("Titan: :Titan continue <file>, a copy made with :Titan share")
  end
  C:request({ op = "continue", path = vim.fn.fnamemodify(vim.fn.expand(path), ":p"), cwd = vim.fn.getcwd() }, function(m)
    if m.type ~= "created" then
      return
    end
    M.open(m.session)
    local feed = C.feeds[m.session]
    vim.api.nvim_buf_set_lines(feed.prompt, 0, -1, false, vim.split(m.draft or "", "\n", { plain = true }))
  end)
end

-- After a feed's windows go, the window left may fall back to another
-- session's feed, without its prompt: that one is shown again, whole.
local function reshow()
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local feed = C.feeds[vim.b[vim.api.nvim_win_get_buf(win)].titan_feed or ""]
    if feed and vim.api.nvim_buf_is_valid(feed.prompt) and #vim.fn.win_findbuf(feed.prompt) == 0 then
      vim.api.nvim_set_current_win(win)
      return feed:show()
    end
  end
end

function M.close()
  local feed = current_feed()
  if not feed then
    return vim.notify("Titan: no session in view")
  end
  feed:close()
  reshow()
end

function M.end_session()
  local feed = current_feed()
  if not feed then
    return vim.notify("Titan: no session in view")
  end
  vim.ui.select({ "End it", "Keep it" }, { prompt = "End this session?" }, function(choice)
    if choice == "End it" then
      C:request({ op = "end", session = feed.key })
      C.feeds[feed.key] = nil
      -- Its prompt too, not only the feed.
      feed:close()
      reshow()
    end
  end)
end

-- Spaces: a name, a goal, a project, and a session doing the work in a
-- worktree of its own, on the branch space/<name>.

local function space_label(sp)
  local mark = sp.needs_you and "⚑" or sp.state == "working" and "…" or sp.gone and "✗" or " "
  local state = sp.gone and "worktree gone" or sp.needs_you and "needs you" or sp.state or "not running"
  return ("%s %s  ·  %s  ·  %s"):format(mark, sp.name, state, sp.goal or "")
end

-- The Spaces list's options: in Rex's palette (neorex), the name on top,
-- the goal under it, the state at the far end.
local function space_opts(prompt)
  return list_opts({
    prompt = prompt,
    format_item = space_label,
    rex = {
      title = function(sp)
        local mark = sp.needs_you and "⚑ " or sp.gone and "✗ " or ""
        return mark .. sp.name
      end,
      subtitle = function(sp)
        return (sp.goal or "") ~= "" and sp.goal or nil
      end,
      detail = function(sp)
        return sp.gone and "worktree gone" or sp.needs_you and "needs you" or sp.state or "not running"
      end,
    },
  })
end

function M.open_space(id)
  C:request({ op = "open_space", space = id }, function(m)
    if m.type == "created" then
      M.open(m.session, m.cwd)
    end
  end)
end

local function space_by(id)
  for _, sp in ipairs(C.spaces) do
    if sp.id == id then
      return sp
    end
  end
end

-- The Space whose agent is in view.
local function space_in_view()
  local feed = current_feed()
  if not feed then
    return nil
  end
  for _, sp in ipairs(C.spaces) do
    if sp.agent == feed.key then
      return sp
    end
  end
end

-- Where the work stands in Space `id`, in a buffer of its own: its goal,
-- what's committed on its branch, what isn't yet, and the change since it
-- started. r reads it again, o opens the Space's session, q closes it.
function M.board(id)
  if not id or id == "" then
    local sp = space_in_view()
    if sp then
      id = sp.id
    else
      return M.spaces("board")
    end
  end
  local sp = space_by(id)
  local name = "titan://board/" .. ((sp and sp.name) or id)
  local buf = vim.fn.bufnr(name)
  if buf == -1 then
    buf = vim.api.nvim_create_buf(false, true)
    vim.api.nvim_buf_set_name(buf, name)
    vim.bo[buf].bufhidden = "hide"
    vim.bo[buf].filetype = "titanboard"
    local function map(lhs, f)
      vim.keymap.set("n", lhs, f, { buffer = buf, nowait = true })
    end
    map("r", function()
      M.board(id)
    end)
    map("o", function()
      M.open_space(id)
    end)
    map("q", "<cmd>close<cr>")
  end
  local function fill(lines)
    vim.bo[buf].modifiable = true
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
    vim.bo[buf].modifiable = false
  end
  if #vim.fn.win_findbuf(buf) == 0 then
    vim.cmd("botright split")
    vim.api.nvim_win_set_buf(0, buf)
  end
  fill({ "Reading where the work stands…" })
  C:request({ op = "board", space = id }, function(m)
    if m.type ~= "board" then
      return fill({ "Titan: " .. (m.error or "no board") })
    end
    local keys = "r again · o its session · q close"
    local lines = { ("# Space: %s   (%s)"):format(m.name or "?", keys), (m.checkout or "") .. (m.branch and ("  ·  " .. m.branch) or ""), "" }
    for _, part in ipairs(m.sections or {}) do
      lines[#lines + 1] = "## " .. part.title
      vim.list_extend(lines, vim.split(part.text or "", "\n", { plain = true }))
      lines[#lines + 1] = ""
    end
    fill(lines)
  end)
end


-- The Spaces picker; `then_board` shows the chosen one's board instead of
-- its agent.
function M.spaces(then_board)
  if #C.spaces == 0 then
    return vim.notify("Titan: no Spaces yet. :Titan space makes one.")
  end
  choose(C.spaces, space_opts("Titan Spaces"), function(sp)
    if not sp then
      return
    end
    if then_board == "board" then
      M.board(sp.id)
    else
      M.open_space(sp.id)
    end
  end)
end

-- A Space no longer used, out of the list after you say so: just the
-- entry, or its worktree too (its session ends, what isn't committed there
-- is lost, its branch keeps its commits). `id` nil: picked from the list.
function M.delete_space(id)
  local function delete(sp)
    local choices = { { key = "keep", label = "Delete the Space, keep its worktree and session" } }
    if sp.checkout and not sp.gone then
      table.insert(choices, {
        key = "tree",
        label = ("Delete the Space and its worktree %s (its session ends, uncommitted changes are lost, %s keeps its commits)"):format(sp.checkout, sp.branch or "its branch"),
      })
    end
    table.insert(choices, { key = "no", label = "Don't delete" })
    M.config.ask(("Titan · Delete Space %s?"):format(sp.name), choices, function(choice)
      if not choice or choice.key == "no" then
        return
      end
      C:request({ op = "delete_space", space = sp.id, worktree = choice.key == "tree" }, function(m)
        if m.type == "deleted" then
          vim.notify(("Titan: Space %s deleted"):format(sp.name))
        else
          vim.notify("Titan: " .. (m.error or "couldn't delete the Space"), vim.log.levels.ERROR)
        end
      end)
    end)
  end
  if id then
    local sp = space_by(id)
    return sp and delete(sp) or vim.notify("Titan: no such Space", vim.log.levels.ERROR)
  end
  if #C.spaces == 0 then
    return vim.notify("Titan: no Spaces yet.")
  end
  choose(C.spaces, space_opts("Titan · Delete which Space?"), function(sp)
    if sp then
      delete(sp)
    end
  end)
end

-- A new Space: its worktree of the project on space/<name>, and its agent,
-- briefed, there.
function M.new_space()
  vim.ui.input({ prompt = "Space name: " }, function(name)
    if not name or name == "" then
      return
    end
    vim.ui.input({ prompt = "Its goal: " }, function(goal)
      if not goal or goal == "" then
        return
      end
      vim.ui.input({ prompt = "Project folder: ", default = vim.fn.getcwd(), completion = "dir" }, function(folder)
        if not folder or folder == "" then
          return
        end
        folder = vim.fn.fnamemodify(vim.fn.expand(folder), ":p"):gsub("/$", "")
        C:request({ op = "new_space", name = name, goal = goal, folder = folder }, function(m)
          if m.type == "created" then
            M.open(m.session, m.cwd)
          end
        end)
      end)
    end)
  end)
end

-- The Inbox: everything across the sessions that needs you, most pressing
-- first. <CR> opens the session; a / A / d allow, allow always (or in this
-- pane), deny; 1-9 picks a question's option, and a answers any question
-- (each of its questions in turn); c clears a finished one; r reads it
-- again; q closes. It reads itself again as sessions change.
local inbox = { buf = nil, items = {} }

local inbox_marks = {
  access = "⚑", permission = "⚑", question = "?", blocked = "⊘", failed = "✗", finished = "●",
}

local function inbox_draw(items)
  inbox.items = items
  local buf = inbox.buf
  if not buf or not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  local lines = { "Inbox  (<CR> open · a allow · A always · d deny · 1-9 pick · c clear · r again · q close)", "" }
  if #items == 0 then
    lines[#lines + 1] = "Nothing needs you."
  end
  for _, it in ipairs(items) do
    local options = ""
    if it.options and #it.options > 0 then
      local picks = {}
      for n, o in ipairs(it.options) do
        picks[#picks + 1] = ("%d) %s"):format(n, o)
      end
      options = "   " .. table.concat(picks, "  ")
    elseif it.word == "question" then
      options = "   a answer"
    end
    lines[#lines + 1] = ("%s %-10s %s · %s · %s%s"):format(inbox_marks[it.word] or " ", it.word, it.title or "?", it.headline or "", it.waited or "", options)
  end
  vim.bo[buf].modifiable = true
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
end

function M.inbox_refresh()
  if inbox.buf and vim.api.nvim_buf_is_valid(inbox.buf) and #vim.fn.win_findbuf(inbox.buf) > 0 then
    C:request({ op = "inbox" }, function(m)
      if m.type == "inbox" then
        inbox_draw(m.items or {})
      end
    end)
  end
end

local function inbox_item()
  local row = vim.api.nvim_win_get_cursor(0)[1] - 2
  return inbox.items[row]
end

local function inbox_act(how)
  local it = inbox_item()
  if not it then
    return
  end
  local s = it.session
  if how == "open" then
    vim.cmd("close")
    return M.open(s)
  elseif it.word == "access" then
    local answer = ({ allow = "once", always = "pane", deny = "deny" })[how]
    if not answer then
      return
    end
    C:request({ op = "answer", ask = it.ask, answer = answer })
  elseif it.word == "permission" and (how == "allow" or how == "deny" or (how == "always" and it.always)) then
    C:request({ op = how == "always" and "allow_always" or how, session = s, request_id = it.request_id })
  elseif it.word == "question" and how == "allow" and type(it.questions) == "table" and #it.questions > 0 then
    return require("titan.questions").ask(it.questions, function(answers)
      if answers then
        C:request({ op = "answer_question", session = s, request_id = it.request_id, answers = answers })
        vim.defer_fn(M.inbox_refresh, 150)
      end
    end, s)
  elseif it.word == "question" and how == "deny" then
    C:request({ op = "deny", session = s, request_id = it.request_id })
  elseif it.word == "question" and type(how) == "number" and it.options and it.options[how] then
    C:request({ op = "answer_question", session = s, request_id = it.request_id, question = it.question, label = it.options[how] })
  elseif it.word == "blocked" and (how == "allow" or (how == "always" and it.exact)) then
    C:request({ op = "allow_blocked", session = s, item = it.item, once = how == "allow" })
  elseif it.word == "finished" and (how == "clear" or how == "deny") then
    C:request({ op = "seen", session = s })
  else
    return
  end
  vim.defer_fn(M.inbox_refresh, 150)
end

function M.inbox()
  if not inbox.buf or not vim.api.nvim_buf_is_valid(inbox.buf) then
    local buf = vim.api.nvim_create_buf(false, true)
    vim.api.nvim_buf_set_name(buf, "titan://inbox")
    vim.bo[buf].bufhidden = "hide"
    vim.bo[buf].filetype = "titaninbox"
    local function map(lhs, f)
      vim.keymap.set("n", lhs, f, { buffer = buf, nowait = true })
    end
    map("<CR>", function() inbox_act("open") end)
    map("a", function() inbox_act("allow") end)
    map("A", function() inbox_act("always") end)
    map("d", function() inbox_act("deny") end)
    map("c", function() inbox_act("clear") end)
    for n = 1, 9 do
      map(tostring(n), function() inbox_act(n) end)
    end
    map("r", M.inbox_refresh)
    map("q", "<cmd>close<cr>")
    inbox.buf = buf
  end
  if #vim.fn.win_findbuf(inbox.buf) == 0 then
    vim.cmd("botright 12split")
    vim.api.nvim_win_set_buf(0, inbox.buf)
  end
  vim.api.nvim_win_set_cursor(0, { 1, 0 })
  M.inbox_refresh()
end

local function pct(xs, p)
  if #xs == 0 then
    return 0
  end
  local s = vim.deepcopy(xs)
  table.sort(s)
  return s[math.max(1, math.ceil(#s * p))]
end

function M.stats(feed)
  feed = feed or current_feed()
  if not feed then
    return nil
  end
  local st = feed.stats
  return {
    messages = st.messages,
    lines = vim.api.nvim_buf_line_count(feed.buf),
    lag_p50 = pct(st.lag, 0.5),
    lag_p95 = pct(st.lag, 0.95),
    lag_max = pct(st.lag, 1),
    apply_p95 = pct(st.apply, 0.95),
    apply_max = pct(st.apply, 1),
  }
end

-- How many sessions need you, have news, and are working.
function M.counts()
  local c = { need = 0, news = 0, working = 0 }
  for _, s in ipairs(C.sessions) do
    if s.needs_you then
      c.need = c.need + 1
    elseif s.unseen then
      c.news = c.news + 1
    elseif s.state == "working" then
      c.working = c.working + 1
    end
  end
  return c
end

function M.statusline()
  local c = M.counts()
  local parts = {}
  if c.need > 0 then
    parts[#parts + 1] = "⚑ " .. c.need
  end
  if c.news > 0 then
    parts[#parts + 1] = "● " .. c.news
  end
  if c.working > 0 then
    parts[#parts + 1] = "… " .. c.working
  end
  return table.concat(parts, " · ")
end

-- For tests and scripts.
function M._state()
  return C
end

-- The session in view's workers and checks: its summary (worker_ledger),
-- the workers it started, and its timers and watches, which `x` stops.
local workers = { buf = nil, key = nil, rows = {} }

function M.workers_draw()
  local buf = workers.buf
  if not buf or not vim.api.nvim_buf_is_valid(buf) or not workers.key then
    return
  end
  local s = by_key(workers.key) or {}
  local lines = { ("Workers of %s  (<CR> open · x stop a check · q close)"):format(s.title or workers.key), "" }
  local rows = {}
  local function add(line, row)
    lines[#lines + 1] = line
    rows[#lines] = row
  end
  if s.ledger and s.ledger ~= "" then
    add("Summary")
    for l in (s.ledger .. "\n"):gmatch("(.-)\n") do
      add("  " .. l)
    end
    add("")
  end
  add("Workers")
  local any = false
  for _, w in ipairs(C.sessions) do
    if w.parent == workers.key then
      any = true
      local state = w.needs_you and "needs you" or (w.state == "working" and (w.activity or "working")) or w.state or "?"
      add(("  %s · %s"):format(w.title or w.key, state), { session = w.key })
    end
  end
  if not any then
    add("  none")
  end
  add("")
  add("Checks")
  if not s.checks or #s.checks == 0 then
    add("  none")
  end
  for _, c in ipairs(s.checks or {}) do
    add(("  %s · %s · %s"):format(c.id, (c.task or ""):gsub("\n.*", ""), c.when or ""), { check = c.id })
  end
  workers.rows = rows
  vim.bo[buf].modifiable = true
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
end

local function workers_act(how)
  local row = workers.rows[vim.api.nvim_win_get_cursor(0)[1]]
  if not row then
    return
  end
  if how == "open" and row.session then
    vim.cmd("close")
    M.open(row.session)
  elseif how == "stop" and row.check then
    C:request({ op = "unschedule", session = workers.key, id = row.check })
  end
end

function M.workers()
  local feed = current_feed()
  if not feed then
    return vim.notify("Titan: no session in view")
  end
  workers.key = feed.key
  if not workers.buf or not vim.api.nvim_buf_is_valid(workers.buf) then
    local buf = vim.api.nvim_create_buf(false, true)
    vim.api.nvim_buf_set_name(buf, "titan://workers")
    vim.bo[buf].bufhidden = "hide"
    vim.bo[buf].filetype = "titanworkers"
    vim.keymap.set("n", "<CR>", function() workers_act("open") end, { buffer = buf, nowait = true })
    vim.keymap.set("n", "x", function() workers_act("stop") end, { buffer = buf, nowait = true })
    vim.keymap.set("n", "q", "<cmd>close<cr>", { buffer = buf, nowait = true })
    workers.buf = buf
  end
  if #vim.fn.win_findbuf(workers.buf) == 0 then
    vim.cmd("botright 12split")
    vim.api.nvim_win_set_buf(0, workers.buf)
  end
  M.workers_draw()
  vim.api.nvim_win_set_cursor(0, { 1, 0 })
end

-- The session in view's MCP servers, as Claude reported them when it started:
-- each with how it connected and, opened with <CR>, its tools. `s` opens an
-- interactive `claude` in the session's folder, as its account, with /mcp,
-- to sign in to a server or fix one; the session takes it in once restarted.
local mcp = { buf = nil, key = nil, reply = nil, open = {}, rows = {} }

local mcp_marks = { connected = "✓", ["needs-auth"] = "⚑", failed = "✗", pending = "…" }
local mcp_words = { connected = "connected", ["needs-auth"] = "needs sign-in", failed = "failed", pending = "connecting" }

function M.mcp_draw()
  local buf, m = mcp.buf, mcp.reply
  if not buf or not vim.api.nvim_buf_is_valid(buf) or not m then
    return
  end
  local s = by_key(mcp.key) or {}
  local lines = { ("MCP servers of %s  (<CR> tools · s sign in with /mcp · r refresh · q close)"):format(s.title or mcp.key), "" }
  local rows = {}
  local servers = m.servers or {}
  if #servers == 0 then
    lines[#lines + 1] = m.started and "  none: this session has no MCP servers" or "  not known yet: the session hasn't started Claude (send it a message)"
  end
  local width = 0
  for _, sv in ipairs(servers) do
    width = math.max(width, vim.fn.strdisplaywidth(sv.name))
  end
  for _, sv in ipairs(servers) do
    local n = #(sv.tools or {})
    local state = mcp_words[sv.status] or sv.status
    local tools = n > 0 and (" · %d tool%s"):format(n, n == 1 and "" or "s") or ""
    lines[#lines + 1] = ("  %s %s%s  %s%s"):format(mcp_marks[sv.status] or "?", sv.name, (" "):rep(width - vim.fn.strdisplaywidth(sv.name)), state, tools)
    rows[#lines] = sv
    if mcp.open[sv.name] then
      for _, t in ipairs(sv.tools or {}) do
        lines[#lines + 1] = "      " .. t
        rows[#lines] = sv
      end
    end
  end
  mcp.rows = rows
  vim.bo[buf].modifiable = true
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
end

function M.mcp_refresh()
  if not mcp.key then
    return
  end
  C:request({ op = "mcp", session = mcp.key }, function(m)
    if m.type == "mcp" then
      mcp.reply = m
      M.mcp_draw()
    end
  end)
end

-- An interactive claude where the session runs, as its account: /mcp there
-- signs in to a server or shows why one failed.
local function mcp_sign_in()
  local m = mcp.reply or {}
  local cwd = m.cwd and m.cwd ~= vim.NIL and m.cwd or vim.fn.getcwd()
  local cmd = { "env", "-u", "CLAUDECODE" }
  if m.config_dir and m.config_dir ~= vim.NIL then
    cmd[#cmd + 1] = "CLAUDE_CONFIG_DIR=" .. m.config_dir
  else
    vim.list_extend(cmd, { "-u", "CLAUDE_CONFIG_DIR" })
  end
  vim.list_extend(cmd, { "claude", "/mcp" })
  vim.cmd("botright 20split | enew")
  vim.fn.jobstart(cmd, { term = true, cwd = cwd })
  vim.cmd("startinsert")
  vim.notify("Titan: sign in with /mcp here, then restart the session (or start a new one) to use the server")
end

function M.mcp()
  local feed = current_feed()
  if not feed then
    return vim.notify("Titan: no session in view")
  end
  if mcp.key ~= feed.key then
    mcp.open, mcp.reply = {}, nil
  end
  mcp.key = feed.key
  if not mcp.buf or not vim.api.nvim_buf_is_valid(mcp.buf) then
    local buf = vim.api.nvim_create_buf(false, true)
    vim.api.nvim_buf_set_name(buf, "titan://mcp")
    vim.bo[buf].bufhidden = "hide"
    vim.bo[buf].filetype = "titanmcp"
    local function map(lhs, f)
      vim.keymap.set("n", lhs, f, { buffer = buf, nowait = true })
    end
    map("<CR>", function()
      local sv = mcp.rows[vim.api.nvim_win_get_cursor(0)[1]]
      if sv then
        mcp.open[sv.name] = not mcp.open[sv.name]
        M.mcp_draw()
      end
    end)
    map("s", mcp_sign_in)
    map("r", M.mcp_refresh)
    map("q", "<cmd>close<cr>")
    mcp.buf = buf
  end
  if #vim.fn.win_findbuf(mcp.buf) == 0 then
    vim.cmd("botright 12split")
    vim.api.nvim_win_set_buf(0, mcp.buf)
  end
  M.mcp_refresh()
end

-- After :restart or a session file, windows come back holding empty buffers
-- named titan://…, which only this plugin can fill. Put each session's feed
-- and prompt back where they were; close Titan's other views (the inbox, a
-- change); drop the names of the rest. Sessions themselves live in titand,
-- so nothing of theirs was lost.
function M.revive()
  local live = {}
  for _, f in pairs(C.feeds) do
    live[f.buf], live[f.prompt] = true, true
  end
  local feeds, dead = {}, {}
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    local name = vim.api.nvim_buf_get_name(buf)
    if not live[buf] and name:find("^titan://") then
      local key, rest = name:match("^titan://(%x+)/(.*)$")
      -- Free the name for the real feed.
      pcall(vim.api.nvim_buf_set_name, buf, ("titan-restored://%d"):format(buf))
      dead[#dead + 1] = buf
      local wins = vim.fn.win_findbuf(buf)
      if key and rest == "prompt" then
        vim.b[buf].titan_prompt = key
      elseif key and not rest:find(" %(") and #wins > 0 then
        vim.b[buf].titan_feed = key
        feeds[#feeds + 1] = { key = key, win = wins[1] }
      else
        for _, w in ipairs(wins) do
          if #vim.api.nvim_tabpage_list_wins(vim.api.nvim_win_get_tabpage(w)) > 1 then
            pcall(vim.api.nvim_win_close, w, true)
          end
        end
      end
    end
  end
  local back = vim.api.nvim_get_current_win()
  for _, f in ipairs(feeds) do
    if vim.api.nvim_win_is_valid(f.win) then
      vim.api.nvim_set_current_win(f.win)
      M.open(f.key)
    end
  end
  if vim.api.nvim_win_is_valid(back) and #feeds == 0 then
    vim.api.nvim_set_current_win(back)
  end
  -- What wasn't filled (a prompt with no feed above it) goes.
  for _, buf in ipairs(dead) do
    if vim.api.nvim_buf_is_valid(buf) then
      for _, w in ipairs(vim.fn.win_findbuf(buf)) do
        if #vim.api.nvim_tabpage_list_wins(vim.api.nvim_win_get_tabpage(w)) > 1 then
          pcall(vim.api.nvim_win_close, w, true)
        end
      end
      if #vim.fn.win_findbuf(buf) == 0 then
        pcall(vim.api.nvim_buf_delete, buf, { force = true })
      end
    end
  end
end

function M.setup(opts)
  M.config = vim.tbl_extend("force", M.config, opts or {})
  Feed.drops = M.config.drops ~= false
  require("titan.markdown").style = M.config.markdown ~= false
  require("titan.markdown").own = M.config.markdown == "titan"
  require("titan.reader").cmd = M.config.reader or false
  require("titan.reader").fetch = whole_conversation
  require("titan.view").fetch = whole_conversation
  local rows = M.config.pictures
  require("titan.pictures").rows = (rows == true and 12) or (type(rows) == "number" and rows > 0 and rows) or false
  if M.config.tools ~= false then
    vim.schedule(function() M.tools(false) end)
  end
  local subs = {
    tools = function() M.tools(true) end,
    new = M.new,
    next = M.next,
    ["end"] = M.end_session,
    close = M.close,
    export = function() M.export("export") end,
    copy = function() M.export("copy") end,
    share = function() M.export("share") end,
    continue = M.continue_shared,
    read = M.read,
    model = function(v) M.set("model", v) end,
    effort = function(v) M.set("effort", v) end,
    rename = function(v) M.rename(v) end,
    mode = function(v) M.set("mode", v) end,
    inbox = M.inbox,
    workers = M.workers,
    mcp = M.mcp,
    restart = M.restart,
    build = function()
      M.build()
    end,
    spaces = function()
      M.spaces()
    end,
    space = function(v)
      if v == "delete" then
        M.delete_space()
      else
        M.new_space()
      end
    end,
    board = M.board,
    browse = function(url)
      url = url ~= "" and url or vim.fn.expand("<cfile>")
      if not url:match("^%a[%w+.-]*://") then
        url = "http://" .. url
      end
      vim.ui.open(url)
    end,
    stats = function()
      print(vim.inspect(M.stats()))
    end,
  }
  vim.api.nvim_create_user_command("Titan", function(o)
    -- :tab Titan, :vert Titan, :split Titan: a place of its own first.
    local before = vim.api.nvim_get_current_win()
    if o.smods.tab ~= -1 then
      -- Under neorex (one tab page) a pane beside instead of a tab.
      vim.cmd(M.neorex() and "botright vnew" or "tabnew")
    elseif o.smods.vertical then
      vim.cmd("vsplit")
    elseif o.smods.horizontal or o.smods.split ~= "" then
      vim.cmd("split")
    end
    local sub, rest = o.args:match("^(%S*)%s*(.*)$")
    if sub == "" then
      -- The place made for it goes again when nothing came to it: the
      -- list closed, or the session picked was already open elsewhere.
      local made = vim.api.nvim_get_current_win()
      local empty = made ~= before and vim.api.nvim_win_get_buf(made) or nil
      return M.pick(function()
        vim.schedule(function()
          if empty and vim.api.nvim_win_is_valid(made) and vim.api.nvim_win_get_buf(made) == empty
            and vim.api.nvim_buf_get_name(empty) == "" and not vim.bo[empty].modified
            and #vim.api.nvim_list_wins() > 1 then
            pcall(vim.api.nvim_win_close, made, false)
            if #vim.fn.win_findbuf(empty) == 0 then
              pcall(vim.api.nvim_buf_delete, empty, {})
            end
          end
        end)
      end, { here = made ~= before })
    end
    local f = subs[sub]
    if not f then
      return vim.notify("Titan: no :Titan " .. sub, vim.log.levels.ERROR)
    end
    f(rest)
  end, {
    nargs = "*",
    complete = function(lead, line)
      if line:match("^%S+%s+new%s") then
        return vim.fn.getcompletion(lead, "dir")
      elseif line:match("^%S+%s+continue%s") then
        return vim.fn.getcompletion(lead, "file")
      elseif line:match("^%S+%s+space%s") then
        return vim.tbl_filter(function(s)
          return s:find(lead, 1, true) == 1
        end, { "delete" })
      end
      return vim.tbl_filter(function(s)
        return s:find(lead, 1, true) == 1
      end, vim.tbl_keys(subs))
    end,
  })
  vim.api.nvim_create_autocmd({ "SessionLoadPost", "VimEnter" }, {
    group = vim.api.nvim_create_augroup("titan_revive", { clear = true }),
    callback = function()
      vim.schedule(M.revive)
    end,
  })
  -- Whether this Neovim has the focus: titand posts macOS notifications
  -- while none has, and opens new panes beside the one that has.
  local group = vim.api.nvim_create_augroup("titan_focus", { clear = true })
  for event, focused in pairs({ FocusGained = true, FocusLost = false }) do
    vim.api.nvim_create_autocmd(event, {
      group = group,
      callback = function()
        if C.pipe then
          local focus = { op = "focus", focused = focused, rex_block = vim.env.REX_BLOCK, tmux_pane = vim.env.TMUX_PANE }
          C:request(focus)
        end
      end,
    })
  end
  M.connect()
end

return M
