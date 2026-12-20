-- What every part of the mddog view shares: the panes open, and talking to
-- Rex about them. Each file beside this one adds to the same table, and
-- view.lua loads them all.

local Rex = require("titan.rex")

local V = {}

-- key -> the Rex block of its mddog pane.
V.panes = {}
-- Commands, for checks to replace: run(argv[, done]), as run.lua says.
V.run = require("titan.run")
-- Rex's own command, or nil.
V.rex = Rex.exe

-- Every block Rex has, or nil.
function V.blocks()
  return Rex.blocks(V.run, V.rex())
end

function V.alive(block)
  for _, b in ipairs(V.blocks() or {}) do
    if b.block_id == block then
      return true
    end
  end
  return false
end

-- The label neorex gives the pane of buffer `buf`: the tail of its name.
function V.label_of(buf)
  local name = vim.api.nvim_buf_get_name(buf)
  return name:match("^titan://[^/]+/(.*)$") or vim.fn.fnamemodify(name, ":t")
end

-- The Rex block showing buffer `buf`, in the Rex window of this Neovim's
-- pane, or nil.
function V.block_of(buf)
  return Rex.labelled(V.blocks(), V.label_of(buf))
end

-- Whether mddog in `block` shows the end of its file: its bar says 100%.
-- `done(yes)` gets it later; without, Neovim waits for Rex to say.
function V.at_end(block, done)
  local function ends(out)
    local last = out and out:match("([^\n]*)%s*$") or ""
    local pct = tonumber(last:match("(%d+)%%%s*$"))
    return pct == nil or pct >= 100
  end
  local ask = { V.rex(), "capture", "-b", block }
  if done then
    return V.run(ask, function(out) done(ends(out)) end)
  end
  return ends(V.run(ask))
end

-- Session `key`'s mddog pane shows the end of its conversation (G), when
-- it has one.
function V.to_end(key)
  local block = V.panes[key]
  if block then
    V.run({ V.rex(), "send", "-b", block, "G" }, function() end)
  end
end

return V
