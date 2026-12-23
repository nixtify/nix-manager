--!nonstrict
-- Asks Nix Manager what it knows and shares the answer with the bar and the tile.
--
-- "nix-manager status" only reads files, so it can run every minute. "nix-manager check" asks the servers of the inputs.

local MINUTE = 60
local RETRY = 15 * MINUTE

local lastTry = 0
local isAsking = false
local isChecking = false

local function now(): number
  return noctalia.nowMs() / 1000
end

local function read(result)
  isAsking = false
  local status = result.exitCode == 0 and noctalia.json.decode(result.stdout) or nil
  if type(status) == "table" then
    noctalia.state.set("status", status)
  elseif result.exitCode == 127 then
    noctalia.state.set("status", { missing = true })
  end
  -- Any other error is over soon, and the last answer is better than none.
end

local function ask()
  if not isAsking then
    isAsking = noctalia.runAsync("nix-manager status", read, 10000)
  end
end

local function checkWhenOld()
  local hours = noctalia.getConfig("check_hours") or 0
  local status = noctalia.state.get("status")
  if hours <= 0 or isChecking or type(status) ~= "table" or status.missing then
    return
  end
  local isOld = now() - (status.checked or 0) >= hours * 60 * MINUTE
  -- Without a network the time of the last check stays old. Do not try again every minute.
  if not isOld or now() - lastTry < RETRY then
    return
  end
  lastTry = now()
  isChecking = noctalia.runAsync("nix-manager check", function()
    isChecking = false
    ask()
  end, 60000)
end

function update()
  ask()
  checkWhenOld()
end

noctalia.setUpdateInterval(MINUTE * 1000)
ask()
