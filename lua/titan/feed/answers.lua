-- Answering what a session waits on: a permission, a question, a blocked
-- action, a folder to trust.

local Items = require("titan.feed.items")
local Questions = require("titan.questions")
local View = require("titan.view")
local F = require("titan.feed.base")

-- The newest question or permission still waiting on the person.
function F:pending()
  local best, row
  for id in pairs(self.asks) do
    local r = self:row_of(id)
    if not row or r > row then
      best, row = self.blocks[id], r
    end
  end
  return best, row
end

-- Takes the person to what is waiting, and for a question asks it.
function F:to_pending(b, row)
  local who = (self.status or {}).agent or "Claude"
  local win = vim.fn.win_findbuf(self.buf)[1]
  if not win and View.panes[self.key] then
    -- Under neorex the session's pane is mddog: what waits is at its end.
    View.to_end(self.key)
    if not Items.is_question(b.item) then
      return vim.notify("Titan: what " .. who .. " wants is at the end of the session's pane: <M-a> allow · <M-A> always · <M-d> deny")
    end
  end
  if win then
    vim.cmd("stopinsert")
    vim.api.nvim_set_current_win(win)
    vim.api.nvim_win_set_cursor(win, { row + 1 + (Items.render(b.item, false)[1] == "" and 1 or 0), 0 })
  end
  if Items.is_question(b.item) then
    vim.notify("Titan: " .. who .. " is waiting on its question; answer it first. Your message stays in the prompt.")
    self:answer_block(b, "allow")
  elseif Items.diffable(b.item) then
    self:diff(b)
  else
    vim.notify("Titan: " .. who .. " is waiting on a permission: a allow · A always · d deny. Your message stays in the prompt.")
  end
end

-- Answers what waits on the person, from anywhere in the feed or prompt.
function F:answer_waiting(op)
  local waiting = self:pending()
  if not waiting then
    return vim.notify("Titan: nothing waits on you")
  end
  self:answer_block(waiting, op)
end

function F:answer(op)
  local b = self:block_at_cursor()
  if b then
    self:answer_block(b, op)
  end
end

function F:answer_block(b, op)
  local k = b.item.kind
  if Items.is_question(b.item) then
    -- a asks each question in turn and sends every answer; allowing it
    -- unanswered would leave Claude with no answer at all.
    local id = b.item.request_id
    if b.item.status ~= "pending" then
      return
    elseif op == "deny" then
      self:request({ op = "deny", request_id = id })
    elseif op == "allow" then
      Questions.ask(b.item.questions, function(answers)
        if answers then
          self:request({ op = "answer_question", request_id = id, answers = answers })
        end
      end, self.key)
    end
  elseif k == "permission" then
    self:request({ op = op, request_id = b.item.request_id })
  elseif k == "blocked" and op ~= "deny" then
    self:request({ op = "allow_blocked", item = b.item.id, once = op == "allow" })
  elseif k == "trust" and op ~= "deny" then
    self:request({ op = "trust" })
  end
end

-- A permission as Markdown: who wants what, the command or file whole.
local function permission_markdown(item)
  local out = { ("## %s wants"):format(item.name or "Claude") }
  local what = Items.asked(item) or item.text
  if type(what) == "string" and what ~= "" then
    local fence = what:find("```", 1, true) and "~~~~" or "```"
    out[#out + 1] = ("%s%s\n%s\n%s"):format(fence, item.command and "sh" or "", what, fence)
  end
  if type(item.description) == "string" and item.description ~= "" and item.description ~= what then
    out[#out + 1] = item.description
  end
  out[#out + 1] = "*In the prompt: <M-a> allow · <M-A> always · <M-d> deny*"
  return table.concat(out, "\n\n") .. "\n"
end

-- Under neorex the session's pane is mddog, not the feed: a permission
-- waiting is shown there in full until it's answered, since Rex's palette
-- and the prompt's bar cut it short. Questions show there when asked.
function F:show_waiting()
  local b = self:pending()
  local md = b and not Items.is_question(b.item) and permission_markdown(b.item) or nil
  if md == self.shown_ask then
    return
  end
  self.shown_ask = md
  View.question(self.key, md)
end

return F
