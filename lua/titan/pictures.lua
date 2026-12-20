-- Pictures in the feed: what a tool handed back (a screenshot, a PNG Claude
-- read), drawn under its row with vim.ui.img. That needs Neovim 0.13 and a
-- terminal with the kitty graphics protocol (kitty, Ghostty, Rex); without
-- them, or for a picture that isn't a PNG, its row says where the file is,
-- and gf opens it.
--
-- vim.ui.img puts a picture at a place on the screen, not in the text: the
-- feed keeps blank rows for each one, and moves the picture onto them as
-- the window scrolls. A picture not wholly in view is hidden, never drawn
-- over another window.

local Config = require("titan.config")

local P = {}

-- Screen rows a picture takes; false: none drawn.
Config.apply(function(config)
  local rows = config.pictures
  P.rows = (rows == true and 12) or (type(rows) == "number" and rows > 0 and rows) or false
end)

-- Whether pictures can be drawn here: asked of the terminal once, when the
-- first picture comes.
local supported
function P.can_draw()
  if not P.rows then
    return false
  end
  if supported == nil then
    supported = false
    -- Under neorex no terminal answers the question: the reply comes back
    -- as keys typed in a window (`\27_Gi=…;EINVAL…`), so it isn't asked.
    if vim.g.neorex then
      return false
    end
    local ok, img = pcall(function() return vim.ui.img end)
    if ok and img and img._supported then
      local asked, yes = pcall(img._supported, { timeout = 500 })
      supported = asked and yes == true
    end
  end
  return supported
end

-- For checks: answers can_draw as told.
function P._assume(yes)
  supported = yes
end

-- A PNG's size in pixels, from its header; nil when it isn't one.
function P.png_size(path)
  local f = io.open(path, "rb")
  if not f then
    return nil
  end
  local head = f:read(24)
  f:close()
  if not head or #head < 24 or head:sub(1, 8) ~= "\137PNG\r\n\26\n" then
    return nil
  end
  local function be32(i)
    local a, b, c, d = head:byte(i, i + 3)
    return ((a * 256 + b) * 256 + c) * 256 + d
  end
  local w, h = be32(17), be32(21)
  if w == 0 or h == 0 then
    return nil
  end
  return w, h
end

-- Rows kept for `path` in the feed: P.rows, and one more so a picture a
-- little taller than guessed stays off the next line; 0 when it can't be
-- drawn here.
function P.rows_for(path)
  if not P.can_draw() or not P.png_size(path) then
    return 0
  end
  return P.rows + 1
end

-- How a cell's height compares to its width, a little over most fonts', so
-- a picture is never guessed narrower than it is.
local CELL = 2.3
-- Columns between the window's edge and a picture, as for a tool's result.
local INDENT = 6

-- Where `path` goes on the screen, at the top-left cell `row`, `col`, in a
-- window `width` wide: its height in rows, or its width when that height
-- would make it wider than the window.
function P.place(path, row, col, width)
  local w, h = P.png_size(path)
  local room = math.max(1, width - INDENT - 1)
  local opts = { row = row, col = col + INDENT, zindex = 50 }
  if w and P.rows * CELL * w / h > room then
    opts.width = room
  else
    opts.height = P.rows
  end
  return opts
end

-- The pictures on screen: key → { id, path, opts }.
local shown = {}

-- Shows what `want` has (key → { path, opts }) and hides the rest of those
-- whose key starts with `owner`.
function P.show(owner, want)
  local img = vim.ui.img
  for key, s in pairs(shown) do
    if key:sub(1, #owner) == owner and not want[key] then
      if img then
        pcall(img.del, s.id)
      end
      shown[key] = nil
    end
  end
  if not img then
    return
  end
  for key, w in pairs(want) do
    local s = shown[key]
    local same_size = s and s.opts.width == w.opts.width and s.opts.height == w.opts.height
    if s and s.path == w.path and same_size then
      if s.opts.row ~= w.opts.row or s.opts.col ~= w.opts.col then
        -- Moved: the same picture placed again, its data not sent twice.
        if pcall(img.set, s.id, { row = w.opts.row, col = w.opts.col }) then
          s.opts = w.opts
        end
      end
    else
      -- New, or another size (vim.ui.img keeps a size once given): drawn anew.
      if s then
        pcall(img.del, s.id)
      end
      local ok, data = pcall(vim.fn.readblob, w.path)
      if ok and data and data ~= "" then
        local done, id = pcall(img.set, data, w.opts)
        if done then
          shown[key] = { id = id, path = w.path, opts = w.opts }
        end
      end
    end
  end
end

-- For checks: what is on screen.
function P._shown()
  return shown
end

return P
