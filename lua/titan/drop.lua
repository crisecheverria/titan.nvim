-- Files dropped on a prompt. A terminal types a dropped file's path, the
-- way its shell would take it: with spaces escaped (`/a/my\ shot.png`), in
-- quotes, or as a file:// URL; several at once, apart by spaces or lines.
-- When all of a paste is such paths to files that are there, it is files
-- to attach, not text.
--
-- A copied picture (a screenshot to the clipboard) is no paste at all: a
-- terminal pastes only text, so with nothing but a picture on the
-- clipboard it pastes nothing. D.clipboard_image saves it to a file to
-- attach instead.

local D = {}

-- Writes the clipboard's picture as PNG to the path in argv; "none" when
-- it holds none.
local MAC_SAVE = [[
on run argv
  try
    set png to the clipboard as «class PNGf»
  on error
    return "none"
  end try
  set f to open for access (POSIX file (item 1 of argv)) with write permission
  set eof f to 0
  write png to f
  close access f
  return "ok"
end run
]]

-- The commands that write the clipboard's picture to stdout, on Linux.
local LINUX_SAVE = {
  { "wl-paste", "--no-newline", "--type", "image/png" },
  { "xclip", "-selection", "clipboard", "-target", "image/png", "-out" },
}

local function run(argv)
  local ok, job = pcall(vim.system, argv, { text = false })
  if not ok then
    return nil
  end
  local done = job:wait(3000)
  return done.code == 0 and done.stdout or nil
end

local function save_linux(path)
  for _, argv in ipairs(LINUX_SAVE) do
    if vim.fn.executable(argv[1]) == 1 then
      local png = run(argv)
      if png and png:sub(2, 4) == "PNG" then
        local f = io.open(path, "wb")
        if f then
          f:write(png)
          f:close()
          return true
        end
      end
    end
  end
  return false
end

-- The clipboard's text, as lines.
function D.clipboard_text()
  return vim.fn.getreg("+", 1, true)
end

-- The clipboard's picture saved as a PNG file, its path; nil when the
-- clipboard holds none.
function D.clipboard_image()
  local dir = vim.fn.stdpath("cache") .. "/titan/pasted"
  vim.fn.mkdir(dir, "p")
  local path = string.format("%s/pasted-%s.png", dir, os.date("%Y%m%d-%H%M%S"))
  local saved
  if vim.fn.has("mac") == 1 then
    saved = vim.trim(run({ "osascript", "-e", MAC_SAVE, path }) or "") == "ok"
  else
    saved = save_linux(path)
  end
  return saved and vim.uv.fs_stat(path) and path or nil
end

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
