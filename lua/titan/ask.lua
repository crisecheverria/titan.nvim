-- What titan.nvim itself asks: a list, a line to type, something to confirm.

local Config = require("titan.config")

local A = {}

-- neorex's own vim.ui function `name`, which asks in Rex's palette; nil when
-- neorex doesn't run this Neovim, or has none.
local function in_rex(name)
  if not Config.neorex() then
    return nil
  end
  local ok, ui = pcall(require, "neorex.ui")
  return ok and type(ui) == "table" and ui[name] or nil
end

-- What titan.nvim itself asks is asked under neorex in Rex's palette,
-- whatever vim.ui is set to, and elsewhere with vim.ui, your usual picker and
-- input. Claude's own questions (questions.lua, notices.lua) aren't asked with
-- these but with own_ui, never in the palette: their text can be long, and
-- the palette cuts long lines.

-- A list (sessions, Spaces, models, whether to end a session), with
-- `opts.rex`'s title, subtitle and detail in the palette if given.
function A.choose(items, opts, done)
  (in_rex("select") or vim.ui.select)(items, opts, done)
end

-- A line to type (a folder, a name, a goal).
function A.type_in(opts, done)
  (in_rex("input") or vim.ui.input)(opts, done)
end

-- Something to confirm, of `choices` { key, label }; `short` and `note` are
-- the row's title and the text under it in the palette, where the label
-- would be cut. A setup's own `ask` is the one asked, under neorex too.
function A.confirm(prompt, choices, done)
  if Config.values.ask ~= Config.default_ask or not in_rex("select") then
    return Config.values.ask(prompt, choices, done)
  end
  A.choose(choices, {
    prompt = prompt,
    format_item = function(c)
      return c.label
    end,
    rex = {
      title = function(c)
        return c.short or c.label
      end,
      subtitle = function(c)
        return c.note
      end,
    },
  }, done)
end

local function snacks_on()
  return package.loaded.snacks and _G.Snacks and Snacks.picker and true or false
end

-- Snacks' options for `row_keys`, each { normal = { "x", ... }, insert =
-- "<c-x>", label = "delete", run = function(item) }: in normal mode (the
-- list, or the filter after <Esc>) its `normal` keys, while typing its
-- `insert` key, run it on the row under the cursor once the list closes.
-- The list's title says which key does what.
local function snacks_row_keys(prompt, row_keys)
  local actions, input, list, said = {}, {}, {}, {}
  for i, k in ipairs(row_keys) do
    local name = "titan_row_" .. i
    actions[name] = function(picker, row)
      picker:close()
      if row and row.item ~= nil then
        vim.schedule(function()
          k.run(row.item)
        end)
      end
    end
    for _, lhs in ipairs(k.normal or {}) do
      input[lhs] = { name, mode = { "n" } }
      list[lhs] = name
    end
    if k.insert then
      input[k.insert] = { name, mode = { "i", "n" } }
      list[k.insert] = name
    end
    local how = table.concat(k.normal or {}, "/")
    if k.insert then
      how = how ~= "" and ("%s (%s while typing)"):format(how, k.insert:gsub("^<c%-", "<C-")) or k.insert
    end
    said[#said + 1] = how .. " " .. k.label
  end
  local title = (prompt or "Select"):gsub("[%s:]*$", "")
  return {
    title = ("%s   ·   %s"):format(title, table.concat(said, "   ·   ")),
    actions = actions,
    win = { input = { keys = input }, list = { keys = list } },
  }
end

-- vim.ui.select's options for a list of sessions or Spaces: `lists`, else
-- for Snacks, its own picker layout without a preview, every row of it.
-- `row_keys` (see snacks_row_keys) work in Snacks' picker only: Rex's
-- palette and other pickers take no keys of ours.
function A.list_opts(opts, row_keys)
  local extra = Config.values.lists
  if extra == nil and snacks_on() then
    local ok, preset = pcall(function()
      return Snacks.picker.config.get({}).layout.preset
    end)
    extra = { snacks = { layout = { preset = (ok and preset) or "default", preview = false, config = function() end } } }
  end
  opts = vim.tbl_extend("force", opts, extra or {})
  if row_keys and #row_keys > 0 and snacks_on() then
    opts.snacks = vim.tbl_deep_extend("force", opts.snacks or {}, snacks_row_keys(opts.prompt, row_keys))
  end
  return opts
end

return A
