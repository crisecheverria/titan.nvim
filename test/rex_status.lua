-- Rex's marks for the session in a prompt: what is sent, and where. Under
-- neorex, to the terminal of the prompt's pane (found through `rex` and
-- `ps`, stood in for here); with Neovim alone in Rex, to Neovim's own.
-- Headless, without titand or Rex: feeds are made by hand.
-- nvim --headless -u NONE -l test/rex_status.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local titan = require("titan")
titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

local S = require("titan.rex_status")
local sent, asked = {}, {}
S.exe = function() return "rex" end
S.has_ui = function() return true end
S.write = function(path, bytes)
  sent[#sent + 1] = { path = path, bytes = bytes }
  return true
end
S.run = function(argv, done)
  asked[#asked + 1] = table.concat(argv, " ")
  local out
  if argv[2] == "block" and argv[3] == "ls" then
    out = vim.json.encode({ blocks = {
      { block_id = "block:me", window_id = "w1", label = "notes.md" },
      { block_id = "block:prompt", window_id = "w1", label = "prompt" },
    } })
  elseif argv[2] == "block" and argv[3] == "call" then
    out = vim.json.encode({ foreground = { pid = 4242, name = "neorex" } })
  elseif argv[1] == "ps" then
    out = "ttys007\n"
  end
  done(out)
end
local function last() return sent[#sent] end
local function decoded(bytes, key)
  local v = bytes:match(key .. "=([^:\27]*)")
  return v and vim.base64.decode(v)
end

-- A feed as far as the marks care: its prompt, its status, what it asks.
local f = { key = "a1", buf = vim.api.nvim_create_buf(true, true), prompt = vim.api.nvim_create_buf(false, true) }
vim.api.nvim_buf_set_name(f.prompt, "titan://a1/prompt")
f.status = { title = "Fix the bar", state = "idle" }
f.working, f.waiting = false, nil
function f:busy() return self.working end
function f:pending() return self.waiting end

vim.env.REX_BLOCK = nil
S.refresh(f)
check(#sent == 0, "outside Rex: nothing sent")

vim.env.REX_BLOCK = "block:me"
S.refresh(f)
check(#sent == 0, "its prompt not shown: nothing sent")

vim.api.nvim_win_set_buf(0, f.prompt)
S.refresh(f)
check(last() and last().path == nil and last().bytes:find("^\27%]7501;state=idle:app=claude%-code:") ~= nil
  and last().bytes:sub(-2) == "\27\\", "Neovim alone in Rex: idle, to its own terminal: " .. vim.inspect(last()))
check(decoded(last().bytes, "title") == "Fix the bar", "named after the session")
local n = #sent
S.refresh(f)
check(#sent == n, "asked again with nothing changed: nothing sent")

vim.g.neorex = true
S.reset()
f.working, f.status.state, f.status.activity = true, "working", "Reading files"
S.refresh(f)
check(last().path == "/dev/ttys007" and last().bytes:find("state=working", 1, true) ~= nil,
  "under neorex: working, to the prompt pane's terminal: " .. vim.inspect(last()))
check(decoded(last().bytes, "msg") == "Reading files", "with what it does")
check(vim.tbl_contains(asked, "rex block call -b block:prompt process") and vim.tbl_contains(asked, "ps -o tty= -p 4242"),
  "the pane found by its label, its program's terminal by ps: " .. vim.inspect(asked))

f.working, f.status.state = false, "idle"
f.waiting = { item = { kind = "permission", name = "Bash", description = "Run the tests" } }
local calls = #asked
S.refresh(f)
check(last().bytes:find("state=blocked:app=claude-code:kind=permission", 1, true) ~= nil
  and decoded(last().bytes, "msg") == "Bash wants: Run the tests", "a permission asked: blocked on you: " .. last().bytes)
check(not vim.tbl_contains(vim.list_slice(asked, calls + 1), "ps -o tty= -p 4242"), "the terminal is kept, not looked for again")

f.waiting = { item = { kind = "permission", questions = { { question = "Which one?" } } } }
S.refresh(f)
check(last().bytes:find("kind=question", 1, true) ~= nil, "a question: blocked, kind question")

f.waiting = nil
f.working, f.status.state = true, "working"
S.refresh(f)
f.working, f.status.state = false, "idle"
S.refresh(f)
check(last().bytes:find("state=done", 1, true) ~= nil, "the turn ended: done, for Rex to show until you look")
n = #sent
S.refresh(f)
check(#sent == n, "and stays done, sent once")

titan.setup({ rex_status = false })
f.working = true
S.refresh(f)
check(#sent == n, "rex_status = false: nothing sent")

print(failed == 0 and "all passed" or (failed .. " failed"))
os.exit(failed == 0 and 0 or 1)
