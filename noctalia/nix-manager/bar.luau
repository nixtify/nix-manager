--!nonstrict
-- The number of updates. A click opens the side panel, a right click opens it on the page Updates.

local MOST_NAMES = 5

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
  if status.updates == 0 then
    add("updates", noctalia.tr("bar.none"))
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

local function render()
  barWidget.setGlyph("snowflake")
  if type(status) ~= "table" or status.missing then
    barWidget.setText("")
    barWidget.setGlyphColor("on_surface")
    barWidget.setTooltip(noctalia.tr(type(status) == "table" and "bar.missing" or "title"))
    barWidget.setVisible(true)
    return
  end
  local needsYou = status.updates > 0 or status.waiting or status.restart
  barWidget.setText(status.updates > 0 and tostring(status.updates) or "")
  barWidget.setGlyphColor(needsYou and "primary" or "on_surface")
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
