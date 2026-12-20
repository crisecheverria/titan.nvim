-- The programs titan.nvim runs beside Neovim, at versions it pins:
-- mddog's reader (`mdd`) and neorex. Both are MIT; `:Titan tools`, and
-- nothing else, downloads them from forks of their own (the `titan` branch,
-- built by its titan-release workflow on titan-v* tags), checks each file
-- against the checksum below, and keeps them in
-- stdpath("data")/titan/tools. bin/ there holds a link to each, which stays
-- put across versions: a shell's `nvim` can start neorex from it (see the
-- README).
--
-- To move to a newer version: tag it on the fork's titan branch, wait for
-- its release, then change `tag` and the checksums here (the release's
-- .sha256 files and checksums.txt).

local Config = require("titan.config")

local T = {}

T.dir = vim.fn.stdpath("data") .. "/titan/tools"
T.bin = T.dir .. "/bin"

T.pins = {
  mdd = {
    repo = "crisecheverria/mddog",
    tag = "titan-v1.15.1",
    asset = function(os, arch) return ("mdd-%s-%s.tar.gz"):format(os, arch) end,
    exe = function() return "mdd" end,
    sha256 = {
      ["mdd-macos-arm64.tar.gz"] = "29d1724dc7120995646adfdfed4961fd1d8134f6f607cd898e5df7af9e9124ed",
      ["mdd-macos-x86_64.tar.gz"] = "8b85e1157b3ccb0b16f6e73ab026a9818a678143253c58b80fb674f320f90225",
      ["mdd-linux-arm64.tar.gz"] = "7fa7d109e7c10bc25358daeaf94b7e72e32f0fa839da2725f0a30db75e523d96",
      ["mdd-linux-x86_64.tar.gz"] = "560c01dfa5caf1b31a3a2a65b78be2c329d19d9f39ad1370f36248cfbdf465df",
    },
  },
  neorex = {
    repo = "crisecheverria/neorex",
    tag = "titan-v0.3.2",
    asset = function(os, arch)
      return ("neorex-%s-%s.tar.gz"):format(arch == "arm64" and "aarch64" or arch, os)
    end,
    exe = function(asset) return asset:gsub("%.tar%.gz$", "") .. "/bin/neorex" end,
    sha256 = {
      ["neorex-aarch64-macos.tar.gz"] = "a1f5a4504a35ed53ef11887138e7b962d32f95a132305af55ef071c69f53e0a6",
      ["neorex-x86_64-macos.tar.gz"] = "0d1eeed2088613e2ebc399fd447521a5ddf256b01c27268023b466881240ddec",
      ["neorex-aarch64-linux.tar.gz"] = "ac149dfa6daf6d73e2eabed9d44a0c20817e9c3cba2db2eb8293d90d1aaa1617",
      ["neorex-x86_64-linux.tar.gz"] = "4713f87eb04bb777ea7eef230cd755ad0cb05daafaa01d7f8038df6d453fc035",
    },
  },
}

-- "macos" or "linux", and "arm64" or "x86_64"; nil elsewhere.
function T.platform()
  local u = vim.uv.os_uname()
  local os = (u.sysname == "Darwin" and "macos") or (u.sysname == "Linux" and "linux") or nil
  local arch = ((u.machine == "arm64" or u.machine == "aarch64") and "arm64") or (u.machine == "x86_64" and "x86_64") or nil
  if os and arch then
    return os, arch
  end
end

-- Where `name`'s pinned version lives once installed.
local function home(name)
  return ("%s/%s/%s"):format(T.dir, name, T.pins[name].tag)
end

-- The installed program `name` (mdd, neorex), its link in bin/; nil when
-- it isn't installed.
function T.path(name)
  local link = T.bin .. "/" .. name
  if vim.fn.executable(link) == 1 then
    return link
  end
end

-- Whether `name`'s pinned version is the one installed.
function T.current(name)
  return vim.uv.fs_stat(home(name) .. "/.done") ~= nil
end

-- done(sum) on the main loop.
local function sha256(file, done)
  local cmd = vim.fn.executable("sha256sum") == 1 and { "sha256sum", file } or { "shasum", "-a", "256", file }
  vim.system(cmd, { text = true }, vim.schedule_wrap(function(r)
    done(r.code == 0 and r.stdout:match("^(%x+)") or nil)
  end))
end

-- Installs `name`'s pinned version, unless it's there; done(err) on the
-- main loop.
local function install(name, done)
  local pin = T.pins[name]
  local sys, arch = T.platform()
  if not sys then
    return done(("no build of %s for this computer"):format(name))
  end
  local asset = pin.asset(sys, arch)
  local want = pin.sha256[asset]
  local dest = home(name)
  local function link()
    vim.fn.mkdir(T.bin, "p")
    local at = T.bin .. "/" .. name
    vim.uv.fs_unlink(at)
    local ok, err = vim.uv.fs_symlink(dest .. "/" .. pin.exe(asset), at)
    return ok and nil or err
  end
  if T.current(name) then
    return done(link())
  end
  if vim.fn.executable("curl") == 0 or vim.fn.executable("tar") == 0 then
    return done("downloading needs curl and tar")
  end
  vim.fn.mkdir(dest, "p")
  local tarball = dest .. "/" .. asset
  local url = pin.url and pin.url(asset)
    or ("https://github.com/%s/releases/download/%s/%s"):format(pin.repo, pin.tag, asset)
  vim.system({ "curl", "-fsSL", "-o", tarball, url }, {}, vim.schedule_wrap(function(got)
    if got.code ~= 0 then
      return done(("couldn't download %s"):format(url))
    end
    sha256(tarball, function(sum)
      if sum ~= want then
        vim.uv.fs_unlink(tarball)
        return done(("%s isn't the file titan.nvim pins (sha256 %s)"):format(asset, sum or "?"))
      end
      vim.system({ "tar", "-xzf", tarball, "-C", dest }, {}, vim.schedule_wrap(function(x)
        vim.uv.fs_unlink(tarball)
        if x.code ~= 0 then
          return done(("couldn't unpack %s"):format(asset))
        end
        vim.fn.writefile({}, dest .. "/.done")
        done(link())
      end))
    end)
  end))
end

-- Installs every pinned program not installed yet; done(errors), a list
-- of what went wrong (empty when all is well), on the main loop.
function T.install(done)
  local names = vim.tbl_keys(T.pins)
  table.sort(names)
  local errors, left = {}, #names
  for _, name in ipairs(names) do
    install(name, function(err)
      if err then
        errors[#errors + 1] = name .. ": " .. err
      end
      left = left - 1
      if left == 0 and done then
        done(errors)
      end
    end)
  end
end

-- What :Titan tools says: each program, its version, where it is.
function T.describe()
  local lines = {}
  local names = vim.tbl_keys(T.pins)
  table.sort(names)
  for _, name in ipairs(names) do
    local pin = T.pins[name]
    local state = T.current(name) and T.path(name) or "not installed"
    lines[#lines + 1] = ("%s %s (github.com/%s): %s"):format(name, pin.tag:gsub("^titan%-", ""), pin.repo, state)
  end
  return table.concat(lines, "\n")
end

-- :Titan tools: mddog's reader and neorex at their pinned versions, each
-- downloaded unless it's there. `say`: tell what's installed, even when
-- nothing changed; else only a download or a failure is told.
function T.run(say)
  if Config.values.tools == false then
    return vim.notify("Titan: tools = false: titan.nvim downloads nothing; the PATH's mdd and neorex are used")
  end
  local missing = vim.tbl_filter(function(name) return not T.current(name) end, vim.tbl_keys(T.pins))
  if #missing > 0 then
    table.sort(missing)
    vim.notify("Titan: downloading " .. table.concat(missing, " and ") .. "…")
  end
  T.install(function(errors)
    if #errors > 0 then
      return vim.notify("Titan: " .. table.concat(errors, "\n"), vim.log.levels.WARN)
    end
    if say or #missing > 0 then
      vim.notify("Titan:\n" .. T.describe())
    end
  end)
end

return T
