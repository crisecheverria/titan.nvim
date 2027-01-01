-- The Inbox: everything across the sessions that needs you, most pressing
-- first. <CR> opens the session; a / A / d allow, allow always (or in this
-- pane), deny; 1-9 picks a question's option, and a answers any question
-- (each of its questions in turn); c clears a finished one; r reads it
-- again; q closes. It reads itself again as sessions change.

local Client = require("titan.client")
local Panel = require("titan.panel")
local Questions = require("titan.questions")
local Sessions = require("titan.sessions")

local I = {}

local panel
local shown = {} -- the items, as listed
local answered = {} -- the ids (id_of) of those answered here
local ABOVE = 2 -- lines over the first item

local MARKS = {
  access = "⚑", permission = "⚑", question = "?", blocked = "⊘", failed = "✗", finished = "●",
}

-- What tells item `it` from the others, however the list is ordered.
local function id_of(it)
  return table.concat({ it.word, tostring(it.session), tostring(it.request_id or it.ask or it.item or "") }, "|")
end

-- The row for a cursor on `row` of the items `old`, now that `items` are
-- listed: its item's, wherever that went. One answered here leaves it on
-- the next that is still there; one gone by itself, over the list, on
-- none, so a key meant for it never answers another.
local function row_after(row, old, items)
  local at = row - ABOVE
  if not old[at] then
    return math.min(row, ABOVE)
  end
  local now = {}
  for n, it in ipairs(items) do
    now[id_of(it)] = n + ABOVE
  end
  while old[at] do
    local id = id_of(old[at])
    if now[id] or not answered[id] then
      return now[id] or 1
    end
    at = at + 1
  end
  return 1
end

-- Item `it` as a row, with the keys that answer it when it is a question.
local function row_of(it)
  local options = ""
  if it.options and #it.options > 0 then
    local picks = {}
    for n, o in ipairs(it.options) do
      picks[#picks + 1] = ("%d) %s"):format(n, o)
    end
    options = "   " .. table.concat(picks, "  ")
  elseif it.word == "question" then
    options = "   a answer"
  end
  return ("%s %-10s %s · %s · %s%s"):format(MARKS[it.word] or " ", it.word, it.title or "?", it.headline or "", it.waited or "", options)
end

local function draw(items)
  local rows = {}
  for _, win in ipairs(vim.fn.win_findbuf(panel.buf)) do
    rows[win] = row_after(vim.api.nvim_win_get_cursor(win)[1], shown, items)
  end
  shown = items
  -- Those gone are forgotten: a session can finish again.
  local still = {}
  for _, it in ipairs(items) do
    still[id_of(it)] = answered[id_of(it)]
  end
  answered = still
  local lines = { "Inbox  (<CR> open · a allow · A always · d deny · 1-9 pick · c clear · r again · q close)", "" }
  if #items == 0 then
    lines[#lines + 1] = "Nothing needs you."
  end
  vim.list_extend(lines, vim.tbl_map(row_of, items))
  panel:fill(lines)
  for win, row in pairs(rows) do
    vim.api.nvim_win_set_cursor(win, { row, 0 })
  end
end

function I.refresh()
  if panel:shown() then
    Client:request({ op = "inbox" }, function(m)
      if m.type == "inbox" and panel:valid() then
        draw(m.items or {})
      end
    end)
  end
end

local function act(how)
  local it = shown[Panel.row() - ABOVE]
  if not it then
    return
  end
  local s = it.session
  if how == "open" then
    vim.cmd("close")
    return Sessions.open(s)
  elseif it.word == "access" then
    local answer = ({ allow = "once", always = "pane", deny = "deny" })[how]
    if not answer then
      return
    end
    Client:request({ op = "answer", ask = it.ask, answer = answer })
  elseif it.word == "permission" and (how == "allow" or how == "deny" or (how == "always" and it.always)) then
    Client:request({ op = how == "always" and "allow_always" or how, session = s, request_id = it.request_id })
  elseif it.word == "question" and how == "allow" and type(it.questions) == "table" and #it.questions > 0 then
    return Questions.ask(it.questions, function(answers)
      if answers then
        answered[id_of(it)] = true
        Client:request({ op = "answer_question", session = s, request_id = it.request_id, answers = answers })
        vim.defer_fn(I.refresh, 150)
      end
    end, s)
  elseif it.word == "question" and how == "deny" then
    Client:request({ op = "deny", session = s, request_id = it.request_id })
  elseif it.word == "question" and type(how) == "number" and it.options and it.options[how] then
    Client:request({ op = "answer_question", session = s, request_id = it.request_id, question = it.question, label = it.options[how] })
  elseif it.word == "blocked" and (how == "allow" or (how == "always" and it.exact)) then
    Client:request({ op = "allow_blocked", session = s, item = it.item, once = how == "allow" })
  elseif it.word == "finished" and (how == "clear" or how == "deny") then
    Client:request({ op = "seen", session = s })
  else
    return
  end
  answered[id_of(it)] = true
  vim.defer_fn(I.refresh, 150)
end

local keys = { r = I.refresh }
for lhs, how in pairs({ ["<CR>"] = "open", a = "allow", A = "always", d = "deny", c = "clear" }) do
  keys[lhs] = function() act(how) end
end
for n = 1, 9 do
  keys[tostring(n)] = function() act(n) end
end
panel = Panel.new("titan://inbox", "titaninbox", keys)

function I.open()
  panel:show(12)
  vim.api.nvim_win_set_cursor(0, { 1, 0 })
  I.refresh()
end

Client.on("sessions", I.refresh)
Client.on("ask", I.refresh)

return I
