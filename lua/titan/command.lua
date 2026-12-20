-- :Titan and what it takes. Each subcommand loads its part when first run.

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
  spaces = function()
    require("titan.spaces").spaces()
  end,
  space = function(rest)
    if rest == "delete" then
      require("titan.spaces").delete_space()
    else
      require("titan.spaces").new_space()
    end
  end,
  side = from("side", "side"),
  board = from("spaces", "board"),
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

local function starting(words, lead)
  return vim.tbl_filter(function(s)
    return s:find(lead, 1, true) == 1
  end, words)
end

-- Makes the :Titan command.
return function()
  vim.api.nvim_create_user_command("Titan", function(o)
    -- :tab Titan, :vert Titan, :split Titan: a place of its own first.
    local before = vim.api.nvim_get_current_win()
    if o.smods.tab ~= -1 then
      -- Under neorex (one tab page) a pane beside instead of a tab.
      vim.cmd(Config.neorex() and "botright vnew" or "tabnew")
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
    f(rest)
  end, {
    nargs = "*",
    complete = function(lead, line)
      if line:match("^%S+%s+new%s") then
        return vim.fn.getcompletion(lead, "dir")
      elseif line:match("^%S+%s+continue%s") then
        return vim.fn.getcompletion(lead, "file")
      elseif line:match("^%S+%s+side%s") then
        return starting({ "left", "right" }, lead)
      elseif line:match("^%S+%s+space%s") then
        return starting({ "delete" }, lead)
      end
      return starting(vim.tbl_keys(subs), lead)
    end,
  })
end
