-- A quest that asks the world for places through `World`, and keeps
-- what it must remember in `state`, which the program saves.

local Q = { id = "wolf_hunt", stages = { "NONE", "STARTED", "DONE" } }

function Q.start(state)
  local home = World.village("Zacisze")
  local lair = World.closest(home, "forest")
  state.lair = lair
  state.wolves = math.random(3, 6)
  state.stage = 1
  print(("Wolves (%d of them) attack %s; their lair is in %s, %d leagues away.")
    :format(state.wolves, home.name, lair.name, World.distance(home, lair)))
end

function Q.hunt(state)
  state.wolves = state.wolves - 1
  state.lair.danger = state.lair.danger - 1
  if state.wolves == 0 then
    state.stage = 2
    print(("The lair in %s is quiet now (danger %d)."):format(state.lair.name, state.lair.danger))
  end
end

return Q
