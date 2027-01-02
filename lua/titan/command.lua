-- :Titan and what it takes. Each subcommand loads its part when first run.

local Ask = require("titan.ask")
local Config = require("titan.config")

-- The function `name` of titan.`module`.
local function from(module, name, ...)
  local given = { ... }
  return function(rest)
    local f = require("titan." .. module)[name]
    if #given > 0 then
      return f(given[1], rest)
    end
    return f(rest)
  end
end

-- Subcommand -> what it does, given what follows it.
local subs = {
  new = from("sessions", "new"),
  antigravity = from("sessions", "new_with", "antigravity"),
  mistral = from("sessions", "new_with", "mistral"),
  next = from("sessions", "next"),
  close = from("sessions", "close"),
  ["end"] = from("sessions", "end_session"),
  rename = from("sessions", "rename"),
  model = from("sessions", "set", "model"),
  effort = from("sessions", "set", "effort"),
  mode = from("sessions", "set", "mode"),
  stats = function()
    print(vim.inspect(require("titan.sessions").stats()))
  end,
  read = from("share", "read"),
  export = from("share", "export", "export"),
  copy = from("share", "export", "copy"),
  share = from("share", "export", "share"),
  continue = from("share", "continue_shared"),
  inbox = from("inbox", "open"),
  workers = from("workers", "open"),
  workflows = from("workflows", "open"),
  mcp = from("mcp", "open"),
  spaces = function(_, how)
    require("titan.spaces").spaces(nil, how)
  end,
  -- :Titan space (or space new): a new Space; delete; <n>, next, prev, last: go to one.
  space = function(rest, how)
    if rest == "delete" then
      require("titan.spaces").delete_space()
    elseif rest == "" or rest == "new" then
      require("titan.spaces").new_space()
    elseif rest:match("^%d+$") then
      require("titan.tabs").go(tonumber(rest), how)
    elseif rest == "next" or rest == "prev" or rest == "last" then
      require("titan.tabs")[rest]()
    else
      vim.notify("Titan: no :Titan space " .. rest, vim.log.levels.ERROR)
    end
  end,
  side = from("side", "side"),
  board = from("spaces", "board"),
  note = from("notes", "open"),
  browse = function(url)
    url = url ~= "" and url or vim.fn.expand("<cfile>")
    if not url:match("^%a[%w+.-]*://") then
      url = "http://" .. url
    end
    vim.ui.open(url)
  end,
  build = function()
    require("titan.build").build()
  end,
  restart = from("client", "restart"),
  tools = function()
    require("titan.tools").run(true)
  end,
}

-- Those that take the folder to start a session in.
local in_a_folder = { new = true, antigravity = true, mistral = true }

-- What :Titan commands lists, in its order: what follows :Titan, and what it
-- does. `types`: it needs something typed after it.
local listed = {
  { "new", "Start a session, in a folder you give" },
  { "antigravity", "Start a session with Google's Antigravity" },
  { "mistral", "Start a session with Mistral's Vibe" },
  { "next", "Open the next session that needs you or has news" },
  { "inbox", "Everything that needs you, across sessions" },
  { "side", "Open or close a session in a column at the side" },
  { "rename", "Rename the session in view" },
  { "model", "Set its model" },
  { "effort", "Set its effort" },
  { "mode", "Set its permission mode" },
  { "workers", "Its summary, workers, timers and watches" },
  { "workflows", "Its workflow runs, live" },
  { "mcp", "Its MCP servers" },
  { "read", "Read the conversation in the Markdown reader" },
  { "export", "Open the conversation as Markdown" },
  { "copy", "Copy the conversation as Markdown" },
  { "share", "Open a copy to give someone, secrets hidden" },
  { "continue", "Carry on from a shared copy: type its file", types = true },
  { "close", "Close the feed in view; its session keeps running" },
  { "end", "End the session in view" },
  { "spaces", "Pick a Space and go to it" },
  { "space new", "Make a new Space" },
  { "space next", "Go to the next Space" },
  { "space prev", "Go to the Space before" },
  { "space last", "Go back to the last Space you were in" },
  { "space delete", "Take a Space out of the list" },
  { "board", "Where the work stands in the Space in view" },
  { "note", "The note of the Space in view" },
  { "browse", "Open the URL under the cursor in your browser" },
  { "stats", "How late the feed in view is drawing" },
  { "tools", "Download mddog's reader and neorex, or say where they are" },
  { "build", "Build titand" },
  { "restart", "Restart titand; sessions keep running" },
}

-- :Titan commands: every subcommand with what it does; the one picked runs,
-- or waits on the command line for what it needs typed.
function subs.commands()
  local width = 0
  for _, c in ipairs(listed) do
    width = math.max(width, #c[1])
  end
  Ask.choose(listed, Ask.list_opts({
    prompt = "Titan · commands",
    format_item = function(c)
      return ("%-" .. width .. "s   %s"):format(c[1], c[2])
    end,
    rex = {
      title = function(c)
        return c[1]
      end,
      subtitle = function(c)
        return c[2]
      end,
    },
  }), function(c)
    if not c then
      return
    end
    if c.types then
      return vim.api.nvim_feedkeys(vim.keycode("<C-\\><C-n>:Titan " .. c[1] .. " "), "n", false)
    end
    vim.cmd("Titan " .. c[1])
  end)
end

-- The keys space_keys = true sets, as { mode, lhs }, to take away again.
local mapped = {}

-- <C-1>..<C-9> go to Space 1..9, <C-,> and <C-.> to the one before and
-- after, <C-`> back to the last one: in normal, insert and terminal mode,
-- when space_keys is true. Taken away again when a later setup() turns it off.
local function space_keys()
  for _, m in ipairs(mapped) do
    pcall(vim.keymap.del, m[1], m[2])
  end
  mapped = {}
  if not Config.values.space_keys then
    return
  end
  local function map(lhs, desc, run)
    for _, mode in ipairs({ "n", "i", "t" }) do
      vim.keymap.set(mode, lhs, function()
        run(require("titan.tabs"))
      end, { desc = desc })
      mapped[#mapped + 1] = { mode, lhs }
    end
  end
  for n = 1, 9 do
    map(("<C-%d>"):format(n), "Titan: Space " .. n, function(tabs)
      tabs.go(n)
    end)
  end
  map("<C-,>", "Titan: the Space before", function(tabs)
    tabs.prev()
  end)
  map("<C-.>", "Titan: the next Space", function(tabs)
    tabs.next()
  end)
  map("<C-`>", "Titan: back to the last Space", function(tabs)
    tabs.last()
  end)
end

local function starting(words, lead)
  return vim.tbl_filter(function(s)
    return s:find(lead, 1, true) == 1
  end, words)
end

-- :Titan space next|prev|last and :Titan board go to a Space's own tab
-- page (the board: the one in view's), whatever :tab or :vert says; and
-- :Titan commands only asks.
local function no_place(sub, rest)
  return sub == "board" or sub == "commands" or (sub == "space" and (rest == "next" or rest == "prev" or rest == "last"))
end

-- Makes the :Titan command, and the Space keys when they are on.
return function()
  space_keys()
  vim.api.nvim_create_user_command("Titan", function(o)
    local sub, rest = o.args:match("^(%S*)%s*(.*)$")
    -- :tab Titan, :vert Titan, :split Titan: a place of its own first;
    -- not for those that wouldn't use it (no_place), which would leave it
    -- empty behind.
    local before = vim.api.nvim_get_current_win()
    if no_place(sub, rest) then
      -- no place made
    elseif o.smods.tab ~= -1 then
      -- Under neorex (one tab page) a pane beside instead of a tab.
      vim.cmd(Config.neorex() and "botright vnew" or "tabnew")
    elseif o.smods.vertical then
      vim.cmd("vsplit")
    elseif o.smods.horizontal or o.smods.split ~= "" then
      vim.cmd("split")
    end
    if sub == "" then
      -- The place made for it goes again when nothing came to it: the
      -- list closed, or the session picked was already open elsewhere.
      local made = vim.api.nvim_get_current_win()
      local empty = made ~= before and vim.api.nvim_win_get_buf(made) or nil
      return require("titan.sessions").pick(function()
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
    -- The place made for it, for the subcommands that open a Space there.
    local how = vim.api.nvim_get_current_win() ~= before and { here = true, tab = o.smods.tab ~= -1 and not Config.neorex() } or nil
    f(rest, how)
  end, {
    nargs = "*",
    complete = function(lead, line)
      if in_a_folder[line:match("^%S+%s+(%S+)%s")] then
        return vim.fn.getcompletion(lead, "dir")
      elseif line:match("^%S+%s+continue%s") then
        return vim.fn.getcompletion(lead, "file")
      elseif line:match("^%S+%s+side%s") then
        return starting({ "left", "right" }, lead)
      elseif line:match("^%S+%s+space%s") then
        return starting({ "delete", "last", "new", "next", "prev" }, lead)
      end
      local names = vim.tbl_keys(subs)
      table.sort(names)
      return starting(names, lead)
    end,
  })
end
