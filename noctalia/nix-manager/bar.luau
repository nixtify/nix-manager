--!nonstrict
-- The number of updates, and "!" if a job did not work. A click opens the side panel, a right click opens it on the page
-- Updates.

local MOST_NAMES = 5
local LOGO_SIZE = 16

-- Made by logo-font.py. "a" and "b" are the two halves of the NixOS logo and lie on top of each other.
local font = noctalia.loadFont("fonts/logo.ttf")

local status = noctalia.state.get("status")

local function ago(time: number): string
  local minutes = math.max(0, math.floor((noctalia.nowMs() / 1000 - time) / 60))
  if minutes < 1 then
    return noctalia.tr("ago.now")
  elseif minutes < 60 then
    return noctalia.trp("ago.minutes", minutes)
  elseif minutes < 48 * 60 then
    return noctalia.trp("ago.hours", minutes // 60)
  end
  return noctalia.trp("ago.days", minutes // (24 * 60))
end

local function rows()
  local list = {}
  local function add(key: string, value: string)
    table.insert(list, { key = noctalia.tr("bar." .. key), value = value })
  end
  -- An older nix-manager does not tell this.
  if status.failed ~= nil then
    add("failed", status.failed.title)
  end
  local silent = status.silent or {}
  if status.problem ~= nil then
    add("updates", status.problem)
  elseif status.updates == 0 then
    add("updates", noctalia.tr(#silent > 0 and "bar.unknown" or "bar.none"))
  end
  -- One row for each name, because a tooltip cuts long rows.
  for index, name in ipairs(status.sources) do
    if index == 1 then
      add("updates", name)
    elseif index <= MOST_NAMES then
      table.insert(list, { key = "", value = name })
    else
      table.insert(list, { key = "", value = noctalia.trp("bar.more", #status.sources - MOST_NAMES) })
      break
    end
  end
  if #silent > 0 then
    add("silent", #silent == 1 and silent[1] or tostring(#silent))
  end
  if status.updates > 0 and status.packages ~= nil then
    add("packages", tostring(status.packages))
  end
  if status.checked ~= nil then
    add("checked", ago(status.checked))
  end
  if status.waiting then
    add("system", noctalia.tr("bar.waiting"))
  elseif status.restart then
    add("system", noctalia.tr("bar.restart"))
  end
  if status.generation ~= nil then
    add("generation", tostring(status.generation))
  end
  if status.store ~= nil then
    add("store", string.format("%.1f GB", status.store / 1e9))
  end
  return list
end

local function half(letter: string, color: string?)
  return ui.label({ text = letter, fontFamily = font, fontSize = LOGO_SIZE, baseline = "inkCentered", color = color })
end

-- Without a color, the logo has the one that icons and text have in this bar.
local function draw(isLit: boolean, text: string?, hasFailed: boolean?)
  local logo = font == nil and ui.glyph({ name = "package", color = isLit and "primary" or nil })
    or ui.row({ gap = 0, align = "center" }, {
      half("a", isLit and "primary" or nil),
      half("b", isLit and "secondary" or nil),
    })
  local parts = { logo }
  if text ~= nil then
    table.insert(parts, ui.label({ text = text }))
  end
  if hasFailed then
    table.insert(parts, ui.label({ text = "!", color = "error" }))
  end
  local isVertical = barWidget.isVertical()
  barWidget.render((isVertical and ui.column or ui.row)({ gap = isVertical and 2 or 6, align = "center" }, parts))
end

local function render()
  if type(status) ~= "table" or status.missing then
    draw(false)
    barWidget.setTooltip(noctalia.tr(type(status) == "table" and "bar.missing" or "title"))
    barWidget.setVisible(true)
    return
  end
  local hasFailed = status.failed ~= nil
  local needsYou = status.updates > 0 or status.waiting or status.restart or hasFailed
  draw(needsYou, status.updates > 0 and tostring(status.updates) or nil, hasFailed)
  barWidget.setTooltip(rows())
  barWidget.setVisible(needsYou or noctalia.getConfig("hide_when_current") ~= true)
end

noctalia.state.watch("status", function(value)
  status = value
  render()
end)

-- The time since the last check goes on without news.
function update()
  render()
end

function onClick()
  noctalia.runAsync("nix-manager panel")
end

function onRightClick()
  noctalia.runAsync("nix-manager panel updates")
end

noctalia.setUpdateInterval(60000)
render()
