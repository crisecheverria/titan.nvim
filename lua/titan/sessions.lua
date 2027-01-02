-- Opening, starting, naming, setting and ending sessions.

local Ask = require("titan.ask")
local Client = require("titan.client")
local Config = require("titan.config")
local Feed = require("titan.feed")
local List = require("titan.list")
local State = require("titan.state")

local S = {}

-- Puts the feed and its prompt in the session's folder, so file links,
-- :!git, pickers and the statusline there speak of the project Claude
-- works in. With :bcd (Neovim 0.13) only those two buffers move, and the
-- tab's other windows keep their folder; before, the whole tab moves.
-- Other tabs keep their own folder.
local function follow(feed, cwd)
  local how = Config.values.follow_folder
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
function S.follow_open()
  if not Config.values.follow_folder or Config.values.follow_folder == "tab" or vim.fn.exists(":bcd") ~= 2 then
    return
  end
  for key, feed in pairs(State.feeds) do
    local s = not feed.followed and List.by_key(key)
    if s and s.cwd then
      follow(feed, s.cwd)
    end
  end
end

-- Opens session `key`'s feed in the current window. `cwd`: the session's
-- folder, when the list doesn't have the session yet.
-- `opts.here`: in the current window, a place made for it; a session
-- already in view is gone to instead.
function S.open(key, cwd, opts)
  local feed = State.feeds[key]
  local s = List.by_key(key)
  if not feed then
    feed = Feed.new(Client, key, s and s.title)
    State.feeds[key] = feed
    Client:request({ op = "open", session = key })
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
-- with, so Enter keeps it; Esc starts nothing). `agent`: one to use instead
-- of Claude, "antigravity" or "mistral".
function S.new(dir, agent)
  if not dir or dir == "" then
    return Ask.type_in({ prompt = ("Titan: new %ssession in "):format(agent and agent:gsub("^%l", string.upper) .. " " or ""), default = vim.fn.fnamemodify(vim.fn.getcwd(), ":~") .. "/", completion = "dir" }, function(folder)
      if folder and folder ~= "" then
        S.new(folder, agent)
      end
    end)
  end
  local cwd = vim.fn.fnamemodify(vim.fn.expand(dir), ":p"):gsub("/$", "")
  if vim.fn.isdirectory(cwd) == 0 then
    return vim.notify("Titan: no folder " .. vim.fn.fnamemodify(cwd, ":~"), vim.log.levels.ERROR)
  end
  Client:request({ op = "new", cwd = cwd, agent = agent }, function(m)
    if m.type == "created" then
      S.open(m.session, cwd)
    end
  end)
end

-- The same with `agent`, as :Titan antigravity and :Titan mistral do.
function S.new_with(agent, dir)
  S.new(dir, agent)
end

-- Opens a Space by its id in its own tab page: set by tabs.lua, which
-- uses this module and so can't be used by it.
S.open_space = nil

-- `done()` runs once a session is opened from the list, or it is closed;
-- `how` goes to S.open. A Space's session (with no `how`) opens as the
-- Space does, in its tab page.
function S.pick(done, how)
  done = done or function() end
  local list = List.ranked()
  if #list == 0 then
    vim.notify("Titan: no sessions yet. :Titan new starts one.")
    return done()
  end
  local widths = List.widths(list)
  local opts = Ask.list_opts({
    prompt = "Titan sessions",
    format_item = function(s)
      return List.label(s, widths)
    end,
  })
  if Config.neorex() then
    -- Rex's palette: the title on top, the folder under it, the state at
    -- the far end. Other pickers ignore it.
    opts.rex = {
      title = function(s)
        local _, n = List.space_of(s)
        local mark = s.needs_you and "⚑ " or s.unseen and "● " or ""
        return mark .. (n and (n .. " ") or "") .. List.name(s)
      end,
      subtitle = function(s)
        return List.where(s)
      end,
      detail = function(s)
        return (s.needs_you and "needs you" or s.state or "") .. (List.old_space(s) and " · Space deleted" or "")
      end,
    }
  end
  Ask.choose(list, opts, function(s)
    local sp = s and List.space_of(s)
    if sp and not how and S.open_space then
      S.open_space(sp.id)
    elseif s then
      S.open(s.key, nil, how)
    end
    done()
  end)
end

function S.next()
  local shown = List.shown_keys()
  for _, s in ipairs(List.ranked()) do
    if (s.needs_you or s.unseen) and not shown[s.key] then
      return S.open(s.key)
    end
  end
  vim.notify("Titan: nothing needs you")
end

local settings = {
  model = { "fable", "opus", "sonnet", "haiku" },
  effort = { "low", "medium", "high", "xhigh", "max" },
  mode = { "manual", "acceptEdits", "auto", "bypassPermissions" },
}

-- Another agent's models are its own, known once it has started.
local function choose_model(st, apply)
  if #(st.models or {}) == 0 then
    return vim.notify(("Titan: %s says which models it has once it has started: send it a message first"):format(st.agent))
  end
  Ask.choose(st.models, {
    prompt = "Titan · model",
    format_item = function(m)
      return m.name
    end,
  }, function(m)
    apply(m and m.id)
  end)
end

-- Sets a setting of the session in view: `value`, else one picked.
function S.set(op, value)
  local feed = List.need_feed()
  if not feed then
    return
  end
  local function apply(v)
    if v and v ~= "" then
      Client:request({ op = op, session = feed.key, [op] = v })
    end
  end
  if value and value ~= "" then
    return apply(value)
  end
  local st = feed.status or {}
  local another = (st.agent or "Claude") ~= "Claude"
  if another and op == "model" then
    return choose_model(st, apply)
  end
  Ask.choose(settings[op], { prompt = "Titan · " .. op }, apply)
end

-- Renames the session in view: to `title`, else to what you type.
function S.rename(title)
  local feed = List.need_feed()
  if not feed then
    return
  end
  local function apply(t)
    t = vim.trim(t or "")
    if t ~= "" then
      Client:request({ op = "rename", session = feed.key, title = t })
    end
  end
  if title and vim.trim(title) ~= "" then
    return apply(title)
  end
  Ask.type_in({ prompt = "Rename session: ", default = (feed.status or {}).title or "" }, apply)
end

-- After a feed's windows go, the window left may fall back to another
-- session's feed, without its prompt: that one is shown again, whole.
local function reshow()
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local feed = State.feeds[vim.b[vim.api.nvim_win_get_buf(win)].titan_feed or ""]
    if feed and vim.api.nvim_buf_is_valid(feed.prompt) and #vim.fn.win_findbuf(feed.prompt) == 0 then
      vim.api.nvim_set_current_win(win)
      return feed:show()
    end
  end
end

function S.close()
  local feed = List.need_feed()
  if not feed then
    return
  end
  feed:close()
  reshow()
end

function S.end_session()
  local feed = List.need_feed()
  if not feed then
    return
  end
  Ask.choose({ "End it", "Keep it" }, { prompt = "End this session?" }, function(choice)
    if choice == "End it" then
      Client:request({ op = "end", session = feed.key })
      State.feeds[feed.key] = nil
      -- Its prompt too, not only the feed.
      feed:close()
      reshow()
    end
  end)
end

-- What share `p` of the numbers `xs` is at most.
local function pct(xs, p)
  if #xs == 0 then
    return 0
  end
  local s = vim.list_slice(xs)
  table.sort(s)
  return s[math.max(1, math.ceil(#s * p))]
end

-- How late the feed in view draws, in milliseconds: the middle and the
-- slowest of its last draws, and the slowest it ever had.
function S.stats(feed)
  feed = feed or List.current_feed()
  if not feed then
    return nil
  end
  local st = feed.stats
  return {
    messages = st.messages,
    lines = vim.api.nvim_buf_line_count(feed.buf),
    lag_p50 = pct(st.lag.kept, 0.5),
    lag_p95 = pct(st.lag.kept, 0.95),
    lag_max = st.lag.max,
    apply_p95 = pct(st.apply.kept, 0.95),
    apply_max = st.apply.max,
  }
end

Client.on("sessions", function(m)
  vim.schedule(S.follow_open)
end)


return S
