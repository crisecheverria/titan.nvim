-- Rex (the terminal), through its own command.

local run = require("titan.run")

local X = {}

-- Rex's own command: on PATH, else the one its server installs.
function X.exe()
  local on_path = vim.fn.exepath("rex")
  if on_path ~= "" then
    return on_path
  end
  local at = vim.fn.expand("~/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex")
  return vim.fn.executable(at) == 1 and at or nil
end

-- Every block (pane) Rex has, or nil. `ask` and `exe`: how to run it and
-- what, when not as here (checks).
function X.blocks(ask, exe)
  exe = exe or X.exe()
  local out = exe and (ask or run)({ exe, "block", "ls", "--json", "--short=false" })
  local ok, said = pcall(vim.json.decode, out or "")
  return ok and type(said) == "table" and type(said.blocks) == "table" and said.blocks or nil
end

-- Of `blocks`, the one labelled `label` in the Rex window of this Neovim's
-- own block, when that is known.
function X.labelled(blocks, label)
  local window
  for _, b in ipairs(blocks or {}) do
    if b.block_id == vim.env.REX_BLOCK then
      window = b.window_id
    end
  end
  for _, b in ipairs(blocks or {}) do
    if b.label == label and (window == nil or b.window_id == window) then
      return b.block_id
    end
  end
end

return X
