-- The two bars of a session: over its feed, who it is and how it goes; over
-- its prompt, what you can do now. A spinner turns in both while Claude
-- works (and Neovide's progress bar fills, progress.lua; Rex's tab shows
-- it, rex_status.lua), and both take the warning colour while it waits on you.

local Items = require("titan.feed.items")
local F = require("titan.feed.base")
local Progress = require("titan.progress")
local RexStatus = require("titan.rex_status")

local uv = vim.uv

local SPIN = { "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }
-- The prompt's bar while nothing happens.
F.PROMPT_BAR = "Prompt · <C-s> send · <M-CR> after this turn · <C-c> interrupt"

-- Whether Claude is at work on this session: a turn going, or a message
-- just sent that titand hasn't said is being worked on yet.
function F:busy()
  local st = self.status or {}
  if st.needs_you then
    return false
  end
  return st.state == "working" or (self.sent_at ~= nil and (uv.hrtime() - self.sent_at) / 1e9 < 10)
end

-- Turns the spinner on while Claude works and off when it stops.
function F:tick()
  if self:busy() then
    if not self.timer then
      self.turn_start = self.turn_start or uv.hrtime()
      self.timer = uv.new_timer()
      self.timer:start(100, 100, vim.schedule_wrap(function()
        if vim.api.nvim_buf_is_valid(self.buf) then
          self:winbar()
        end
      end))
      Progress.refresh()
    end
  elseif self.timer then
    self.timer:stop()
    self.timer:close()
    self.timer, self.turn_start = nil, nil
    Progress.refresh()
  end
end

-- The bars of a session waiting on you: the warning colour as background,
-- so it shows from across the screen. Made again when the colours change
-- (a day/night switch); a colour scheme may set TitanNeedsYou itself.
local function needs_you_colour()
  local warn = vim.api.nvim_get_hl(0, { name = "DiagnosticWarn", link = false })
  local normal = vim.api.nvim_get_hl(0, { name = "Normal", link = false })
  vim.api.nvim_set_hl(0, "TitanNeedsYou", {
    default = true,
    bg = warn.fg or "Orange",
    fg = normal.bg or (vim.o.background == "dark" and "Black" or "White"),
    bold = true,
  })
end
needs_you_colour()
vim.api.nvim_create_autocmd("ColorScheme", {
  group = vim.api.nvim_create_augroup("titan_colours", { clear = true }),
  callback = needs_you_colour,
})
local NEEDS_YOU = "WinBar:TitanNeedsYou,WinBarNC:TitanNeedsYou"

-- Sets a window's bar, in the warning colour while the session waits on you.
local function set_bar(win, text, waiting)
  if vim.wo[win].winbar ~= text then
    vim.wo[win].winbar = text
  end
  local hl = vim.wo[win].winhighlight
  if waiting and hl ~= NEEDS_YOU then
    vim.wo[win].winhighlight = NEEDS_YOU
  elseif not waiting and hl == NEEDS_YOU then
    vim.wo[win].winhighlight = ""
  end
end

function F:winbar()
  self:tick()
  local st = self.status or {}
  local parts = { "Titan" }
  local cwd = st.cwd or self.cwd
  if type(cwd) == "string" and cwd ~= "" then
    parts[#parts + 1] = vim.fn.fnamemodify(cwd, ":~")
  end
  parts[#parts + 1] = st.title or ""
  local state = st.state or "?"
  local working
  if st.needs_you then
    state = "needs you" .. (st.why and (": " .. st.why) or "")
  elseif self.timer then
    local secs = math.floor((uv.hrtime() - self.turn_start) / 1e9)
    local frame = SPIN[math.floor(uv.hrtime() / 1e8) % #SPIN + 1]
    local what = (st.state == "working" and st.activity and st.activity ~= "") and st.activity or "working"
    working = ("%s %s… %ds"):format(frame, what, secs)
    state = working
  end
  parts[#parts + 1] = state
  if st.model then
    parts[#parts + 1] = st.model .. (st.effort and (" " .. st.effort) or "")
  end
  if st.mode and st.mode ~= "manual" then
    parts[#parts + 1] = ({ acceptEdits = "accept edits", auto = "auto", bypassPermissions = "YOLO" })[st.mode] or st.mode
  end
  if st.queued and st.queued > 0 then
    parts[#parts + 1] = st.queued .. " queued"
  end
  local text = table.concat(parts, " · "):gsub("%%", "%%%%")
  local waiting = self:pending()
  local needs_you = waiting ~= nil or st.needs_you == true
  for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
    set_bar(win, text, needs_you)
  end
  local who = st.agent or "Claude"
  local bar = F.PROMPT_BAR
  if waiting and Items.is_question(waiting.item) then
    bar = "Prompt · " .. who .. " asks you: <M-a> answer · <M-d> don't answer · <M-g> show it"
  elseif waiting then
    local what = Items.one_line(Items.asked(waiting.item) or waiting.item.text)
    if vim.fn.strchars(what) > 60 then
      what = vim.fn.strcharpart(what, 0, 59) .. "…"
    end
    bar = ("Prompt · %s wants: %s · <M-a> allow · <M-A> always · <M-d> deny · <M-g> show it"):format(
      waiting.item.name or who, what:gsub("%%", "%%%%"))
  elseif st.needs_you then
    bar = "Prompt · " .. who .. " waits on you above"
  elseif working then
    bar = "Prompt · " .. working:gsub("%%", "%%%%") .. " · <M-CR> after this turn · <C-c> interrupt"
  end
  -- Files attached to the next message: in the bar too, which never
  -- scrolls away as the row above the prompt can.
  if self.attached and #self.attached > 0 then
    local names = vim.tbl_map(function(path) return vim.fn.fnamemodify(path, ":t") end, self.attached)
    local files = ("📎 %s (<M-x> removes)"):format(table.concat(names, " · ")):gsub("%%", "%%%%")
    bar = bar:gsub("^Prompt · ", function() return "Prompt · " .. files .. " · " end, 1)
  end
  for _, win in ipairs(vim.fn.win_findbuf(self.prompt)) do
    set_bar(win, bar, needs_you)
  end
  RexStatus.refresh(self)
end

return F
