-- What titand sends for a session, drawn in batches at most every `frame_ms`.

local Config = require("titan.config")
local Reader = require("titan.reader")
local View = require("titan.view")
local F = require("titan.feed.base")

local uv = vim.uv

-- How many draws :Titan stats counts over.
local KEPT = 1000

-- The last KEPT numbers put in, and the largest there ever was.
function F.samples()
  local s = { kept = {}, max = 0, at = 0 }
  function s:add(ms)
    self.at = self.at % KEPT + 1
    self.kept[self.at] = ms
    self.max = math.max(self.max, ms)
  end
  return s
end

local function now_ms()
  local s, us = uv.gettimeofday()
  return s * 1000 + us / 1000
end

-- A line from titand for this session; drawn with the others in its frame.
function F:receive(m)
  self.queue[#self.queue + 1] = m
  if self.scheduled then
    return
  end
  self.scheduled = true
  local since = (uv.hrtime() - (self.last_flush or 0)) / 1e6
  vim.defer_fn(function()
    self:flush()
  end, math.max(0, math.floor((Config.values.frame_ms or 16) - since)))
end

function F:flush()
  self.scheduled = false
  self.last_flush = uv.hrtime()
  local q = self.queue
  if #q == 0 or not vim.api.nvim_buf_is_valid(self.buf) then
    return
  end
  self.queue = {}
  local started = uv.hrtime()
  local follow = {}
  local count = vim.api.nvim_buf_line_count(self.buf)
  for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
    follow[win] = vim.api.nvim_win_get_cursor(win)[1] >= count - 1
  end
  local oldest = math.huge
  local pending
  local function put_stream()
    if pending then
      self:stream_add(pending)
      pending = nil
    end
  end
  for _, m in ipairs(q) do
    oldest = math.min(oldest, m.t or math.huge)
    local t = m.type
    if t == "stream" then
      pending = (pending or "") .. m.text
      self.live = (self.live or "") .. m.text
    else
      put_stream()
      if t == "reset" then
        self:reset(m.items)
        -- A /clear, or the conversation loaded: the reader catches up.
        self.reader_reset = true
      elseif t == "append" then
        self:append(m.items)
      elseif t == "update" then
        self:update(m.items)
      elseif t == "stream_set" then
        self:stream_set(m.text)
        self.live = m.text
      elseif t == "status" then
        local was = self.status and self.status.title
        self.status = m.status
        if m.status and type(m.status.title) == "string" and m.status.title ~= was then
          -- Renamed: the buffer's name follows, for :ls and the statusline.
          pcall(vim.api.nvim_buf_set_name, self.buf, ("titan://%s/%s"):format(self.key, m.status.title))
        end
        if m.status and (m.status.state == "working" or m.status.needs_you) then
          self.sent_at = nil
        end
      end
    end
  end
  put_stream()
  local last = vim.api.nvim_buf_line_count(self.buf)
  for win, yes in pairs(follow) do
    if yes and vim.api.nvim_win_is_valid(win) then
      vim.api.nvim_win_set_cursor(win, { last, 0 })
    end
  end
  local st = self.stats
  st.apply:add((uv.hrtime() - started) / 1e6)
  if oldest < math.huge then
    st.lag:add(now_ms() - oldest)
  end
  st.messages = st.messages + #q
  self:mark_markdown()
  -- A new reply: in the reader, when it follows this session.
  if self.reader_reset or self.last_reply ~= self.reader_seen then
    self.reader_reset = nil
    self.reader_seen = self.last_reply
    Reader.follow(self.key, self.last_reply)
    -- A reply done, or a /clear: the session's mddog pane gets it whole.
    self.live = nil
    View.refresh(self.key)
  elseif self.live then
    View.live(self.key, self.live)
  end
  self:winbar()
  self:follow_diff()
  self:show_waiting()
  self:jump_button()
  self:place_pictures()
end

return F
