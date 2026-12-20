-- The conversation in view out of Neovim (a file, the clipboard, the
-- reader), and a shared one back in.

local Client = require("titan.client")
local Config = require("titan.config")
local List = require("titan.list")
local Sessions = require("titan.sessions")
local State = require("titan.state")

local S = {}

-- The conversation in view as Markdown: in a buffer (`how` "export" or
-- "share", the cleaned copy), or on the clipboard ("copy").
function S.export(how)
  local feed = List.need_feed()
  if not feed then
    return
  end
  Client:request({ op = "export", session = feed.key, shared = how == "share" }, function(m)
    if m.type ~= "export" then
      return vim.notify("Titan: " .. (m.error or "couldn't export"), vim.log.levels.ERROR)
    end
    if how == "copy" then
      vim.fn.setreg("+", m.text)
      return vim.notify("Titan: copied the conversation")
    end
    -- In a tab of its own; under neorex (one tab page) a pane beside.
    vim.cmd(Config.neorex() and "botright vnew" or "tabnew")
    local buf = vim.api.nvim_get_current_buf()
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, vim.split(m.text, "\n", { plain = true }))
    vim.bo[buf].filetype = "markdown"
    vim.bo[buf].modified = false
    local name = (m.title or "session"):gsub("[^%w%-_ ]", ""):gsub("%s+", "-")
    vim.api.nvim_buf_set_name(buf, vim.fn.getcwd() .. "/" .. name .. (how == "share" and "-shared" or "") .. ".md")
    vim.bo[buf].modified = true
    if how == "share" then
      vim.notify(("Titan: a cleaned copy (%d things hidden). Read it before you give it to anyone, then :w"):format(m.hidden or 0))
    else
      vim.notify("Titan: :w to save it")
    end
  end)
end

-- The reply under the cursor in the feed, else the whole conversation, in
-- the reader beside Neovim (reader.lua); with reader_whole, always the
-- whole conversation.
function S.read()
  local feed = List.need_feed()
  if feed then
    feed:read()
  end
end

-- A new session carrying on from a shared copy: its first message in the
-- prompt, unsent, since someone else wrote what it points to.
function S.continue_shared(path)
  if not path or path == "" then
    return vim.notify("Titan: :Titan continue <file>, a copy made with :Titan share")
  end
  Client:request({ op = "continue", path = vim.fn.fnamemodify(vim.fn.expand(path), ":p"), cwd = vim.fn.getcwd() }, function(m)
    if m.type ~= "created" then
      return
    end
    Sessions.open(m.session)
    local feed = State.feeds[m.session]
    vim.api.nvim_buf_set_lines(feed.prompt, 0, -1, false, vim.split(m.draft or "", "\n", { plain = true }))
  end)
end

return S
