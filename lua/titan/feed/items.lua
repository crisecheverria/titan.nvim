-- A feed item as lines of text: what each kind (a message, a tool, its
-- result, a permission, ...) looks like. Nothing here touches a buffer.

local Pictures = require("titan.pictures")

local I = {}

function I.split(text)
  return vim.split(text or "", "\n", { plain = true })
end

function I.one_line(text)
  return ((text or ""):gsub("\n", " "))
end

-- Claude's question (AskUserQuestion): each one with its options while it
-- waits, then each with what was answered.
local function render_questions(item)
  local st = item.status or ""
  local out = { "" }
  for _, q in ipairs(item.questions) do
    local header = (q.header or "") ~= "" and (q.header .. ": ") or ""
    local line = ("  ? %s%s"):format(header, I.one_line(q.question))
    if st == "pending" then
      out[#out + 1] = line .. (q.multi and "   (pick any)" or "")
      for n, o in ipairs(q.options or {}) do
        local about = (o.description or "") ~= "" and ("  —  " .. I.one_line(o.description)) or ""
        out[#out + 1] = ("      %d. %s%s"):format(n, o.label or "", about)
      end
    else
      local answer = type(item.answers) == "table" and item.answers[q.question]
      out[#out + 1] = line .. "   " .. (answer and ("→ " .. I.one_line(answer)) or (st == "denied" and "not answered" or st))
    end
  end
  if st == "pending" then
    out[#out + 1] = "      a answer · d don't answer"
  end
  return out
end

-- What a permission asks to do, in Claude's own words: the command for
-- Bash, the file for an edit or a write, else the tool's input.
function I.asked(item)
  if type(item.command) == "string" and item.command ~= "" then
    return item.command
  elseif type(item.path) == "string" then
    return vim.fn.fnamemodify(item.path, ":~:.")
  elseif type(item.input) == "string" and item.input ~= "" and item.input ~= "{}" then
    return item.input
  end
end

-- At most `max` lines of `text`, each indented, and how many were left out.
local function indented(text, max)
  local out, lines = {}, I.split(text)
  for i = 1, math.min(#lines, max) do
    out[#out + 1] = "      " .. lines[i]
  end
  if #lines > max then
    out[#out + 1] = ("      … %d more lines"):format(#lines - max)
  end
  return out
end

function I.is_question(item)
  return item.kind == "permission" and type(item.questions) == "table" and #item.questions > 0
end

-- A permission to change a file, whose change can be shown before and after.
function I.diffable(item)
  return item.kind == "permission" and item.path ~= nil and (item.old ~= nil or item.content ~= nil)
end

-- A tool result's pictures, each a row and the blank rows it is drawn on:
-- added to `out`, and where each one is, for drawing and gf.
local function render_pictures(item, out)
  local where = {}
  for _, path in ipairs(item.pictures or {}) do
    local w, h = Pictures.png_size(path)
    out[#out + 1] = ("      ▣ picture%s · gf opens it"):format(w and (" %d×%d"):format(w, h) or "")
    local rows = Pictures.rows_for(path)
    where[#where + 1] = { path = path, label = #out - 1, offset = #out, rows = rows }
    for _ = 1, rows do
      out[#out + 1] = ""
    end
  end
  return where
end

-- Lines for one item; `open` shows a folded item whole. Second: where its
-- pictures are, for a tool result that has some. Third: which of its lines
-- are Markdown, { from, to } (`to` not included); the others are Titan's.
function I.render(item, open)
  local k = item.kind
  if k == "user" then
    local out = { "" }
    if (item.text or "") ~= "" or not item.attachments then
      for _, l in ipairs(I.split(item.text)) do
        out[#out + 1] = "> " .. l
      end
    end
    if type(item.attachments) == "table" and #item.attachments > 0 then
      out[#out + 1] = "> 📎 " .. table.concat(item.attachments, " · ")
    end
    return out, nil, { 0, #out }
  elseif k == "assistant" then
    local out = { "" }
    vim.list_extend(out, I.split(item.text))
    return out, nil, { 0, #out }
  elseif k == "thinking" then
    local lines = I.split(item.text)
    if not open then
      return { ("  ✻ Thinking · %d lines"):format(#lines) }
    end
    local out = { "  ✻ Thinking" }
    for _, l in ipairs(lines) do
      out[#out + 1] = "    " .. l
    end
    return out
  elseif k == "tool" then
    local what = item.description or item.summary or ""
    local line = ("  ● %s  %s"):format(item.name or "?", I.one_line(what))
    if item.file then
      line = line .. "  " .. item.file
    end
    return { line }
  elseif k == "tool_result" then
    local lines = I.split(item.text)
    local pictures = #(item.pictures or {})
    local text = vim.trim(item.text or "") ~= ""
    local head
    if item.is_error then
      head = "    ⎿ error: " .. (lines[1] or "")
    elseif pictures > 0 and not text then
      head = pictures == 1 and "    ⎿ a picture" or ("    ⎿ %d pictures"):format(pictures)
    else
      head = ("    ⎿ %d lines"):format(#lines)
    end
    local out = { head }
    local md
    if open and text then
      out[#out + 1] = "```"
      vim.list_extend(out, lines)
      out[#out + 1] = "```"
      md = { 1, #out }
    end
    -- Pictures show folded or not: they are what the result is for.
    return out, render_pictures(item, out), md
  elseif I.is_question(item) then
    return render_questions(item)
  elseif k == "permission" then
    local st = item.status or ""
    local what = I.asked(item)
    if st ~= "pending" then
      -- Answered: one line, what it was and what became of it.
      return { "", ("  ⚠ %s: %s   %s"):format(item.name or "?", I.one_line(what or item.text), st) }
    end
    -- Waiting: what it would do, in full, so the answer is to that.
    local out = { "", ("  ⚠ %s wants to: %s"):format(item.name or "?", I.one_line(item.description or item.text)) }
    if what then
      vim.list_extend(out, indented(what, 15))
    end
    out[#out + 1] = "    a allow · A always · d deny" .. (I.diffable(item) and " · D diff" or "")
    return out
  elseif k == "blocked" then
    local keys = item.allowed and "   allowed" or "   a allow once"
    return { ("  ⛔ %s blocked: %s%s"):format(item.name or "?", I.one_line(item.text), keys) }
  elseif k == "trust" then
    return { "", ("  ⚠ Claude Code hasn't been trusted in %s   a trust it"):format(item.text or "") }
  else
    return { ("  · %s"):format(I.one_line(item.text)) }
  end
end

return I
