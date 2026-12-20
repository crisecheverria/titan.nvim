-- One session's feed in a buffer, and its prompt box.
--
-- Each feed item is a block of lines whose first line an extmark holds, so
-- a block is redrawn in place when its item changes. The reply arriving is
-- a tail after the last block, added to with nvim_buf_set_text; it always
-- keeps one line, so its mark never falls off the buffer's end. Tool
-- results and thinking start folded to one line; <CR> opens or closes one.
-- Messages are drawn in batches at most every `frame_ms`.

-- This file makes a feed; each of its concerns is a file in feed/.

local Markdown = require("titan.markdown")
local F = require("titan.feed.base")

require("titan.feed.blocks")
require("titan.feed.stream")
require("titan.feed.bars")
require("titan.feed.pictures")
require("titan.feed.jump")
require("titan.feed.answers")
require("titan.feed.diff")
require("titan.feed.prompt")
require("titan.feed.read")
require("titan.feed.keys")
require("titan.feed.windows")

function F.new(client, key, title)
  local self = setmetatable({
    client = client,
    key = key,
    blocks = {}, -- item id -> its block
    by_mark = {}, -- a block's extmark -> its id
    pic_blocks = {}, -- ids of blocks with pictures
    asks = {}, -- ids of blocks waiting on the person
    queue = {},
    stats = { lag = F.samples(), apply = F.samples(), messages = 0 },
  }, F)
  self.buf = vim.api.nvim_create_buf(true, true)
  pcall(vim.api.nvim_buf_set_name, self.buf, ("titan://%s/%s"):format(key, title or "session"))
  Markdown.setup_buf(self.buf)
  vim.bo[self.buf].bufhidden = "hide"
  vim.bo[self.buf].modifiable = false
  self.tail = vim.api.nvim_buf_set_extmark(self.buf, F.ns, 0, 0, { right_gravity = false })
  self.prompt = vim.api.nvim_create_buf(false, true)
  pcall(vim.api.nvim_buf_set_name, self.prompt, ("titan://%s/prompt"):format(key))
  vim.bo[self.prompt].filetype = "markdown"
  -- A prompt is one message: wrap it on screen, never with hard line breaks
  -- (markdown's ftplugin adds "t" to formatoptions, and 'textwidth' may be set).
  vim.bo[self.prompt].textwidth = 0
  vim.bo[self.prompt].wrapmargin = 0
  vim.bo[self.prompt].formatoptions = vim.bo[self.prompt].formatoptions:gsub("[ta]", "")
  vim.bo[self.prompt].bufhidden = "hide"
  vim.b[self.buf].titan_feed = key
  vim.b[self.prompt].titan_prompt = key
  self:keys()
  local group = vim.api.nvim_create_augroup("titan_jump_" .. key, { clear = true })
  vim.api.nvim_create_autocmd({ "WinScrolled", "WinResized", "CursorMoved", "BufWinEnter", "BufWinLeave", "WinClosed", "TabEnter", "VimResized" }, {
    group = group,
    callback = function()
      vim.schedule(function()
        self:jump_button()
        self:place_pictures()
      end)
    end,
  })
  vim.api.nvim_create_autocmd("BufWipeout", {
    buffer = self.buf,
    callback = function()
      if self.timer then
        self.timer:stop()
        self.timer:close()
        self.timer = nil
      end
      client:closed(key)
      self.pic_blocks = {}
      self:place_pictures()
      if vim.api.nvim_buf_is_valid(self.prompt) then
        vim.api.nvim_buf_delete(self.prompt, { force = true })
      end
    end,
  })
  return self
end

-- Asks titand for something of this session.
function F:request(op)
  op.session = self.key
  self.client:request(op)
end

return F
