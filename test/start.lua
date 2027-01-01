-- titand, started by a Neovim that has quit since, can still say things: a
-- pipe to that Neovim would be closed, and titand would end at its next
-- message. Headless, with a script in titand's place.
-- nvim --headless -u NONE -l test/start.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
local dir = vim.fn.tempname()
vim.fn.mkdir(dir, "p")
local script, said, up = dir .. "/titand.sh", dir .. "/said", dir .. "/up"
-- It speaks once its Neovim is gone.
vim.fn.writefile({
  "#!/bin/sh",
  "trap '' PIPE",
  "echo up > '" .. up .. "'",
  "i=0",
  'while kill -0 "$1" 2>/dev/null && [ $i -lt 100 ]; do sleep 0.1; i=$((i+1)); done',
  "(echo out) 2>/dev/null && out=ok || out=closed",
  "(echo err >&2) && err=ok || err=closed",
  "echo \"$out $err\" > '" .. said .. ".part' && mv '" .. said .. ".part' '" .. said .. "'",
}, script)
vim.fn.setfperm(script, "rwxr-xr-x")
vim.fn.writefile({
  ("vim.opt.rtp:prepend(%q)"):format(here),
  ("require('titan').setup({ cmd = { %q, tostring(vim.fn.getpid()) }, tools = false, notify = false, socket = %q })"):format(script, dir .. "/none.sock"),
  ("vim.wait(5000, function() return vim.uv.fs_stat(%q) ~= nil end)"):format(up),
}, dir .. "/start.lua")
vim.system({ vim.v.progpath, "--headless", "-u", "NONE", "-l", dir .. "/start.lua" }):wait(10000)
vim.wait(15000, function() return vim.uv.fs_stat(said) ~= nil end)
local got = vim.uv.fs_stat(said) and vim.fn.readfile(said)[1] or "nothing"
print((got == "ok ok" and "ok   " or "FAIL ") .. "titand can write to stdout and stderr after its Neovim quit: " .. got)
vim.fn.delete(dir, "rf")
os.exit(got == "ok ok" and 0 or 1)
