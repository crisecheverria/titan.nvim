-- R: the conversation, or a reply, in the reader beside Neovim.

local Config = require("titan.config")
local Conversation = require("titan.conversation")
local Reader = require("titan.reader")
local F = require("titan.feed.base")

-- The reply under the cursor in the feed, else the whole conversation; with
-- `reader_whole`, always the whole conversation.
function F:read()
  Reader.whole = Config.reader_whole()
  Reader.current = self.key
  if not Reader.whole and vim.api.nvim_get_current_buf() == self.buf then
    local b = self:block_at_cursor()
    if b and b.item.kind == "assistant" and vim.trim(b.item.text or "") ~= "" then
      return Reader.show(b.item.text)
    end
  end
  Conversation.whole(self.key, Reader.show)
end

return F
