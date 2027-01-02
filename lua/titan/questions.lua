-- Claude's questions (AskUserQuestion), put to the person one at a time
-- with vim.ui.select, so whatever picker Neovim has is the one that asks;
-- never Rex's palette, even when neorex has put it there (own_ui.lua).
--
-- A question with one pick is a list of its options and "Something else…",
-- which takes the person's own words. One with several picks is the same
-- list asked again after each pick, marking what is picked, until "Done".
-- One with no options is typed. Leaving any of them answers nothing: the
-- question stays open in the feed.

local List = require("titan.list")
local View = require("titan.view")
local own_ui = require("titan.own_ui")

local Q = {}

local OTHER = "Something else…"

local function title(q)
  local header = (q.header or "") ~= "" and (q.header .. ": ") or ""
  return header .. (q.question or "")
end

local function typed(q, done)
  own_ui("input")({ prompt = title(q) .. " " }, function(text)
    text = text and vim.trim(text) or ""
    done(text ~= "" and text or nil)
  end)
end

local function label(row)
  if row.done then
    return "Done"
  end
  local mark = row.picked == nil and "" or (row.picked and "[x] " or "[ ] ")
  local text = row.other and (row.text and (OTHER .. " " .. row.text) or OTHER) or row.label
  local about = (row.description or "") ~= "" and ("  —  " .. row.description:gsub("\n", " ")) or ""
  return mark .. text .. about
end

local function one_pick(q, done)
  local rows = {}
  for _, o in ipairs(q.options) do
    rows[#rows + 1] = { label = o.label, description = o.description }
  end
  rows[#rows + 1] = { other = true }
  own_ui("select")(rows, { prompt = title(q), format_item = label }, function(row)
    if not row then
      return done(nil)
    elseif row.other then
      return vim.schedule(function() typed(q, done) end)
    end
    done(row.label)
  end)
end

local function several(q, done)
  local picked, other = {}, nil
  local function again()
    local rows = {}
    for _, o in ipairs(q.options) do
      rows[#rows + 1] = { label = o.label, description = o.description, picked = picked[o.label] == true }
    end
    rows[#rows + 1] = { other = true, text = other, picked = other ~= nil }
    rows[#rows + 1] = { done = true }
    own_ui("select")(rows, { prompt = title(q) .. " (pick any, then Done)", format_item = label }, function(row)
      if not row then
        return done(nil)
      elseif row.done then
        local all = {}
        for _, o in ipairs(q.options) do
          if picked[o.label] then
            all[#all + 1] = o.label
          end
        end
        all[#all + 1] = other
        -- Done with nothing picked asks again: an answer is a pick.
        if #all == 0 then
          return vim.schedule(again)
        end
        return done(table.concat(all, ", "))
      elseif row.other and other then
        other = nil
        return vim.schedule(again)
      elseif row.other then
        return vim.schedule(function()
          typed(q, function(text)
            other = text
            vim.schedule(again)
          end)
        end)
      end
      picked[row.label] = not picked[row.label] or nil
      vim.schedule(again)
    end)
  end
  again()
end

-- `questions` in full, as Markdown: each one with every option and its
-- whole description. Under neorex it's shown in the session's mddog pane
-- while they're asked, since Rex's palette cuts long lines.
function Q.markdown(questions, who)
  local out = { "## " .. (who or "Claude") .. " asks" }
  for _, q in ipairs(questions) do
    local head = (q.header or "") ~= "" and ("**" .. q.header .. "** · ") or ""
    out[#out + 1] = head .. (q.question or "") .. (q.multi and " *(pick any)*" or "")
    for i, o in ipairs(q.options or {}) do
      local about = (o.description or "") ~= "" and ("\n   " .. o.description:gsub("\n", "\n   ")) or ""
      out[#out + 1] = ("%d. **%s**%s"):format(i, o.label or "", about)
    end
  end
  out[#out + 1] = "*Answer in the list, or " .. OTHER .. " to write your own.*"
  return table.concat(out, "\n\n") .. "\n"
end

-- Asks each of `questions` in turn. done(answers): each question's text to
-- what was picked (several joined with ", ") or written; nil when the
-- person left one unanswered. `key`: the session asking; under neorex its
-- pane shows the questions in full meanwhile.
function Q.ask(questions, done, key)
  if key and View.on() then
    View.question(key, Q.markdown(questions, List.agent(key)))
    local finish = done
    done = function(answers)
      View.question(key, nil)
      finish(answers)
    end
  end
  local answers, at = {}, 0
  local function next()
    at = at + 1
    local q = questions[at]
    if not q then
      return done(answers)
    end
    local ask = #(q.options or {}) == 0 and typed or (q.multi and several or one_pick)
    ask(q, function(answer)
      if not answer then
        return done(nil)
      end
      answers[q.question] = answer
      vim.schedule(next)
    end)
  end
  next()
end

return Q
