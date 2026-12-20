-- Neovim's own vim.ui.select and vim.ui.input, for what must not be asked in
-- Rex's palette, which cuts long lines: Claude's questions, and a session
-- asking to run a command.
--
-- neorex can put its palette in vim.ui's place (vim.g.neorex_config's `ui`).
-- What it replaced, your picker or Neovim's, is the one given then; the rest
-- of Neovim keeps asking in Rex.

-- The vim.ui function `name` ("select", "input") that isn't neorex's.
return function(name)
  -- Loaded whenever its function is in vim.ui.
  local rex = package.loaded["neorex.ui"]
  if type(rex) ~= "table" or vim.ui[name] ~= rex[name] or type(rex.set) ~= "function" then
    return vim.ui[name]
  end
  -- neorex keeps what it replaced to itself, and gives it back when turned
  -- off: off and on again, with nothing run between.
  rex.set(name, false)
  local own = vim.ui[name]
  rex.set(name, true)
  return own
end
