-- Files dropped on a prompt. A terminal types a dropped file's path, the
-- way its shell would take it: with spaces escaped (`/a/my\ shot.png`), in
-- quotes, or as a file:// URL; several at once, apart by spaces or lines.
-- When all of a paste is such paths to files that are there, it is files
-- to attach, not text.

local D = {}

-- file:// URL to a path: vim.uri on Neovim 0.13, vim.uri_to_fname before.
local function from_url(url)
  local to_fname = type(vim.uri) == "table" and vim.uri.to_fname or vim.uri_to_fname
  local ok, path = pcall(to_fname, url)
  return ok and path or nil
end

-- The words of `text` as a shell splits them: \ escapes the next
-- character, quotes keep spaces. nil when a quote isn't closed.
local function words(text)
  local out, cur, quote = {}, {}, nil
  local i = 1
  while i <= #text do
    local c = text:sub(i, i)
    if quote then
      if c == quote then
        quote = nil
      else
        cur[#cur + 1] = c
      end
    elseif c == "\\" and i < #text then
      i = i + 1
      cur[#cur + 1] = text:sub(i, i)
    elseif c == "'" or c == '"' then
      quote = c
    elseif c:match("%s") then
      if #cur > 0 then
        out[#out + 1] = table.concat(cur)
        cur = {}
      end
    else
      cur[#cur + 1] = c
    end
    i = i + 1
  end
  if quote then
    return nil
  end
  if #cur > 0 then
    out[#out + 1] = table.concat(cur)
  end
  return out
end

-- The files `text` names, when it is nothing but paths to files that are
-- there; else nil, and it is pasted as text.
function D.paths(text)
  local list = words(vim.trim(text or ""))
  if not list or #list == 0 then
    return nil
  end
  local paths = {}
  for _, w in ipairs(list) do
    if w:match("^file://") then
      w = from_url(w)
    elseif w:sub(1, 2) == "~/" then
      w = vim.env.HOME .. w:sub(2)
    end
    if not w or w:sub(1, 1) ~= "/" or not vim.uv.fs_stat(w) then
      return nil
    end
    paths[#paths + 1] = w
  end
  return paths
end

return D
