-- Spaces: a name, a goal, a project, and a session doing the work in a
-- worktree of its own, on the branch space/<name>.

local Ask = require("titan.ask")
local Client = require("titan.client")
local Notes = require("titan.notes")
local Panel = require("titan.panel")
local State = require("titan.state")
local Strip = require("titan.strip")
local Tabs = require("titan.tabs")

local S = {}

local function space_label(sp)
  local mark = sp.needs_you and "⚑" or sp.state == "working" and "…" or sp.gone and "✗" or " "
  local state = sp.gone and "worktree gone" or sp.needs_you and "needs you" or sp.state or "not running"
  return ("%s %s  ·  %s  ·  %s"):format(mark, sp.name, state, sp.goal or "")
end

-- The Spaces list's options: in Rex's palette (neorex), the name on top,
-- the goal under it, the state at the far end. `row_keys`: keys on a row,
-- in Snacks' picker (Ask.list_opts).
local function space_opts(prompt, row_keys)
  return Ask.list_opts({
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
  }, row_keys)
end

-- Opens Space `id`'s session in the Space's own tab page (tabs.lua).
-- `how`: the place :tab, :vert or :split Titan made for it.
function S.open_space(id, how)
  Tabs.open(id, how)
end

local function space_by(id)
  for _, sp in ipairs(State.spaces) do
    if sp.id == id then
      return sp
    end
  end
end

local boards = {} -- a Space's name -> its board: the panel, and the Space's id

local function board_of(id, name)
  if not boards[name] then
    local board = {}
    local keys = {
      r = function()
        S.board(board.id)
      end,
      o = function()
        S.open_space(board.id)
      end,
    }
    board.panel = Panel.new("titan://board/" .. name, "titanboard", keys)
    boards[name] = board
  end
  boards[name].id = id
  return boards[name].panel
end

-- Where the work stands in Space `id`, in a buffer of its own: its goal,
-- what's committed on its branch, what isn't yet, and the change since it
-- started. r reads it again, o opens the Space's session, q closes it.
function S.board(id)
  if not id or id == "" then
    local sp = Strip.in_view()
    if sp then
      id = sp.id
    else
      return S.spaces("board")
    end
  end
  local sp = space_by(id)
  local panel = board_of(id, (sp and sp.name) or id)
  Tabs.to_tab(id)
  panel:show()
  panel:fill({ "Reading where the work stands…" })
  Client:request({ op = "board", space = id }, function(m)
    if m.type ~= "board" then
      return panel:fill({ "Titan: " .. (m.error or "no board") })
    end
    local keys = "r again · o its session · q close"
    local lines = { ("# Space: %s   (%s)"):format(m.name or "?", keys), (m.checkout or "") .. (m.branch and ("  ·  " .. m.branch) or ""), "" }
    for _, part in ipairs(m.sections or {}) do
      lines[#lines + 1] = "## " .. part.title
      vim.list_extend(lines, vim.split(part.text or "", "\n", { plain = true }))
      lines[#lines + 1] = ""
    end
    panel:fill(lines)
  end)
end


-- The Spaces picker; `then_board` shows the chosen one's board instead of
-- its agent. x or d on a row (<C-x> while typing) deletes that Space, as
-- :Titan space delete does, then the list is back. `how`: as open_space's.
function S.spaces(then_board, how)
  if #State.spaces == 0 then
    return vim.notify("Titan: no Spaces yet. :Titan space makes one.")
  end
  local delete = {
    normal = { "x", "d" },
    insert = "<c-x>",
    label = "delete",
    run = function(sp)
      S.delete_space(sp.id, function()
        if #State.spaces > 0 then
          S.spaces(then_board, how)
        end
      end)
    end,
  }
  Ask.choose(State.spaces, space_opts("Titan Spaces", { delete }), function(sp)
    if not sp then
      return
    end
    if then_board == "board" then
      S.board(sp.id)
    else
      S.open_space(sp.id, how)
    end
  end)
end

-- A Space no longer used, out of the list after you say so: just the
-- entry, or its worktree too (its session ends, what isn't committed there
-- is lost, its branch keeps its commits). `id` nil: picked from the list.
-- `after()` runs once it's answered: deleted, not, or nothing chosen.
function S.delete_space(id, after)
  after = after or function() end
  local function delete(sp)
    local choices = {
      {
        key = "keep",
        label = "Delete the Space, keep its worktree and session",
        short = "Delete the Space only",
        note = "Keeps its worktree and session",
      },
    }
    if sp.checkout and not sp.gone then
      table.insert(choices, {
        key = "tree",
        label = ("Delete the Space and its worktree %s (its session ends, uncommitted changes are lost, %s keeps its commits)"):format(sp.checkout, sp.branch or "its branch"),
        short = "Delete it and its worktree, uncommitted changes lost",
        -- The path last: the palette cuts a long line's end.
        note = ("Ends its session, %s keeps its commits · %s"):format(sp.branch or "its branch", vim.fn.fnamemodify(sp.checkout, ":~")),
      })
    end
    table.insert(choices, { key = "no", label = "Don't delete" })
    Ask.confirm(("Titan · Delete Space %s?"):format(sp.name), choices, function(choice)
      if not choice or choice.key == "no" then
        return after()
      end
      Client:request({ op = "delete_space", space = sp.id, worktree = choice.key == "tree" }, function(m)
        if m.type == "deleted" then
          -- Out of the list now, not when titand next sends it: a list
          -- shown again at once (after()) has it gone.
          State.spaces = vim.tbl_filter(function(s)
            return s.id ~= sp.id
          end, State.spaces)
          Strip.refresh()
          vim.notify(("Titan: Space %s deleted"):format(sp.name))
        else
          vim.notify("Titan: " .. (m.error or "couldn't delete the Space"), vim.log.levels.ERROR)
        end
        after()
      end)
    end)
  end
  if id then
    local sp = space_by(id)
    if not sp then
      return vim.notify("Titan: no such Space", vim.log.levels.ERROR)
    end
    return delete(sp)
  end
  if #State.spaces == 0 then
    return vim.notify("Titan: no Spaces yet.")
  end
  Ask.choose(State.spaces, space_opts("Titan · Delete which Space?"), function(sp)
    if sp then
      delete(sp)
    end
  end)
end

-- A new Space: its worktree of the project on space/<name>, and its agent,
-- briefed, there, shown in a tab page of the Space's own.
function S.new_space()
  Ask.type_in({ prompt = "Space name: " }, function(name)
    if not name or name == "" then
      return
    end
    Ask.type_in({ prompt = "Its goal: " }, function(goal)
      if not goal or goal == "" then
        return
      end
      Ask.type_in({ prompt = "Project folder: ", default = vim.fn.getcwd(), completion = "dir" }, function(folder)
        if not folder or folder == "" then
          return
        end
        folder = vim.fn.fnamemodify(vim.fn.expand(folder), ":p"):gsub("/$", "")
        Client:request({ op = "new_space", name = name, goal = goal, folder = folder }, function(m)
          if m.type == "created" then
            Notes.made({ id = m.space, name = name, goal = goal, project = folder })
            Tabs.show({ id = m.space, checkout = m.cwd }, m.session, m.cwd)
          end
        end)
      end)
    end)
  end)
end

return S
