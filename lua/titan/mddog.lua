-- What mddog (https://mddog.dev) needs of a file it shows: where the files
-- are kept, and pictures as links it can draw.

local D = {}

-- The folder of the files mddog shows.
function D.dir()
  local d = vim.fn.stdpath("cache") .. "/titan/read"
  vim.fn.mkdir(d, "p")
  return d
end

-- mddog's `e` opens $EDITOR, else vi; a pane may not get the shell's.
function D.editor()
  return (vim.env.EDITOR and vim.env.EDITOR ~= "") and vim.env.EDITOR or vim.v.progpath
end

-- `text` in `file`, its pictures as links mddog draws; nil when it can't be
-- written. Written in place, so an mddog watching the file sees it change.
function D.write(file, text)
  local f = io.open(file, "w")
  if not f then
    return nil
  end
  f:write(D.local_images(text))
  f:close()
  return file
end

-- mddog shows only pictures inside a root folder (here the home folder),
-- and reads a path starting with / from that root. A picture's absolute
-- path becomes a file:// link, which it takes; one outside home is copied
-- beside the reader's file first.
function D.local_images(text)
  local home = vim.uv.os_homedir() or vim.env.HOME or ""
  return (text:gsub("(!%[[^%]]*%]%()([^%)%s]+)", function(head, path)
    -- A link's spaces and brackets come escaped (%20).
    path = path:gsub("%%(%x%x)", function(h)
      return string.char(tonumber(h, 16))
    end)
    if path:sub(1, 2) == "~/" then
      path = home .. path:sub(2)
    end
    if path:sub(1, 1) ~= "/" or vim.fn.filereadable(path) == 0 then
      return nil
    end
    if home == "" or not vim.startswith(path, home .. "/") then
      local copy = D.dir() .. "/img/" .. vim.fn.sha256(path):sub(1, 16) .. "." .. (path:match("%.(%w+)$") or "png")
      vim.fn.mkdir(D.dir() .. "/img", "p")
      -- Copied once: its name is a hash of where it is.
      if not vim.uv.fs_stat(copy) and not vim.uv.fs_copyfile(path, copy) then
        return nil
      end
      path = copy
    end
    -- vim.uri on Neovim 0.13, vim.uri_from_fname before.
    local from_fname = type(vim.uri) == "table" and vim.uri.from_fname or vim.uri_from_fname
    return head .. from_fname(path)
  end))
end

-- Pictures whose path the person typed in a message (a screenshot's,
-- spaces as "\ "), when the file is there: shown at the end of that
-- message, in the whole conversation's Markdown (## You sections).
local PICTURE = { png = true, jpg = true, jpeg = true, gif = true, webp = true }

local function typed_paths(line)
  local found = {}
  local held = line:gsub("\\ ", "\1")
  for raw in held:gmatch("(~?/[^%s'\"`<>]+)") do
    local path = raw:gsub("\1", " "):gsub("[%.,;:!%?%)%]]+$", "")
    local ext = (path:match("%.(%w+)$") or ""):lower()
    if PICTURE[ext] then
      local full = path:sub(1, 2) == "~/" and ((vim.uv.os_homedir() or "") .. path:sub(2)) or path
      if vim.fn.filereadable(full) == 1 then
        found[#found + 1] = full
      end
    end
  end
  return found
end

function D.typed_pictures(text)
  local out, section, under, read = {}, nil, {}, {}
  local function put_under()
    local seen = {}
    for _, path in ipairs(under) do
      -- Once each; and not one Claude read under the message: the
      -- picture its Read hands back shows already.
      if not seen[path] and not read[path] then
        seen[path] = true
        out[#out + 1] = "![](" .. path:gsub("[ %(%)]", function(c)
          return ("%%%02X"):format(c:byte())
        end) .. ")"
        out[#out + 1] = ""
      end
    end
    under, read = {}, {}
  end
  for line in (text .. "\n"):gmatch("(.-)\n") do
    if line:match("^## ") then
      put_under()
      section = line:sub(4)
    elseif section == "You" then
      local tool, arg = line:match("^%- (%u[%w_]*): (.*)$")
      if tool == "Read" then
        read[arg] = true
      elseif not tool and not line:match("^!%[") then
        -- The person's own words: not a tool's row, nor a picture's link
        -- the export put there.
        vim.list_extend(under, typed_paths(line))
      end
    end
    out[#out + 1] = line
  end
  put_under()
  return (table.concat(out, "\n"):gsub("\n+$", "\n"))
end

return D
