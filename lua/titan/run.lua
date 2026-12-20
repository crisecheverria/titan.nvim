-- Runs a command, at most 3 seconds: what it printed, or nil and why not.
-- With `done`, `done(printed, why)` gets that later, on the main loop, and
-- Neovim goes on meanwhile; without, Neovim waits.

local LIMIT_MS = 3000

local function said(res)
  if not res or res.code ~= 0 then
    return nil, res and vim.trim((res.stderr or "") .. (res.stdout or "")) or "no answer"
  end
  return vim.trim(res.stdout or "")
end

return function(argv, done)
  if done then
    local later = vim.schedule_wrap(function(res) done(said(res)) end)
    local ok, err = pcall(vim.system, argv, { text = true, timeout = LIMIT_MS }, later)
    if not ok then
      later({ code = 1, stderr = tostring(err) })
    end
    return
  end
  local ok, res = pcall(function()
    return vim.system(argv, { text = true }):wait(LIMIT_MS)
  end)
  if not ok then
    return nil, tostring(res)
  end
  return said(res)
end
