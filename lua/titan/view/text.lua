-- The file mddog shows for a session: its whole conversation since the last
-- /clear, written again when a reply is done or the conversation is cleared,
-- and with the reply being written added at the end as it comes, a few times
-- a second at most. mddog reloads the file when it changes.

local Conversation = require("titan.conversation")
local List = require("titan.list")
local Mddog = require("titan.mddog")
local V = require("titan.view.base")

-- key -> the whole conversation last fetched.
V.base = {}
-- fetch(key, done(text)): the whole conversation of session `key`.
V.fetch = Conversation.whole
-- Milliseconds between writes of a reply being written.
V.every = 250

function V.file(key)
  return Mddog.dir() .. "/" .. key .. ".md"
end

-- key -> the conversation as last written, and the questions Claude has
-- open, shown in full after it (Rex's palette cuts long lines).
local shown, asking = {}, {}

-- key -> the text to write once Rex has said where mddog is in its file.
local held = {}

-- Writes `text`; when `follow`, the pane `block` is sent G after, to show
-- the new end too.
local function put(key, text, block, follow)
  Mddog.write(V.file(key), text)
  if follow then
    vim.defer_fn(function()
      if V.panes[key] == block then
        V.to_end(key)
      end
    end, 300)
  end
end

-- `text` in the session's file, with the open questions after it. mddog
-- reloads it where it was: when it showed the end (or `to_end`), it shows
-- the new end. Rex is asked which without waiting; of what comes
-- meanwhile, the last is written.
function V.write(key, text, to_end)
  shown[key] = text
  if asking[key] then
    text = text:gsub("%s+$", "") .. "\n\n" .. asking[key]
  end
  local block = V.panes[key]
  if not block or to_end then
    held[key] = nil
    return put(key, text, block, block and to_end)
  end
  local asked = held[key] ~= nil
  held[key] = text
  if asked then
    return
  end
  V.at_end(block, function(follow)
    local newest = held[key]
    held[key] = nil
    if newest and V.panes[key] == block then
      put(key, newest, block, follow)
    end
  end)
end

-- The conversation `base` with the reply being written, `text`, after it;
-- `who` writes it, Claude unless another agent does.
function V.with_live(base, text, who)
  base = base:gsub("%s+$", "")
  return base .. (base == "" and "" or "\n\n") .. "## " .. (who or "Claude") .. "\n\n" .. text
end

-- key -> the reply being written and the timer that writes it.
local timers = {}

-- The whole conversation fetched again and written; a reply still waiting
-- to be written is dropped, the whole one has it. `to_end`: mddog shows its
-- end after, wherever it was.
function V.refresh(key, to_end)
  if not V.panes[key] or not V.fetch then
    return
  end
  if timers[key] then
    timers[key].text = nil
  end
  V.fetch(key, function(text)
    if type(text) == "string" then
      V.base[key] = text
      local t = timers[key]
      V.write(key, (t and t.text) and V.with_live(text, t.text, List.agent(key)) or text, to_end)
    end
  end)
end

-- The reply being written, `text`, after the conversation so far; written
-- at most every V.every ms.
function V.live(key, text)
  if not V.panes[key] or type(text) ~= "string" or text == "" then
    return
  end
  timers[key] = timers[key] or {}
  local t = timers[key]
  t.text = text
  if t.timer then
    return
  end
  t.timer = vim.defer_fn(function()
    t.timer = nil
    if V.panes[key] and t.text then
      V.write(key, V.with_live(V.base[key] or "", t.text, List.agent(key)))
    end
  end, V.every)
end

-- Shows `md`, Claude's open questions in full, at the end of the session's
-- pane until they're answered (`md` nil takes them away).
function V.question(key, md)
  if not V.panes[key] then
    return
  end
  asking[key] = md
  V.write(key, shown[key] or V.base[key] or "", md ~= nil)
end

return V
