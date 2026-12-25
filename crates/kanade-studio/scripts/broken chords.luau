-- Plays the chords of a pattern one note after another.
-- @pattern = ""  The pattern with chords
-- @step = 0.5  Beats from note to note
-- @way = "up"  up, down, both or chance
local p = kanade.song()
for _, q in p.patterns do
	if q.name == args.pattern or tostring(q.id) == tostring(args.pattern) then
		-- Notes that begin together are a chord.
		local chords, starts = {}, {}
		for _, n in q.notes do
			local at = math.floor(n.start * 16 + 0.5) / 16
			if not chords[at] then chords[at] = {}; table.insert(starts, at) end
			table.insert(chords[at], n)
		end
		table.sort(starts)
		local out = {}
		for _, at in starts do
			local c = chords[at]
			table.sort(c, function(a, b) return a.pitch < b.pitch end)
			local long = 0
			for _, n in c do long = math.max(long, n.length) end
			local n, count = #c, math.max(1, math.floor(long / args.step + 0.01))
			for i = 0, count - 1 do
				local k = i % n + 1
				if args.way == "down" then k = n - i % n
				elseif args.way == "both" and n > 1 then
					local r = i % (2 * n - 2)
					k = if r < n then r + 1 else 2 * n - 1 - r
				elseif args.way == "chance" then k = math.random(n) end
				table.insert(out, {
					start = at + i * args.step, length = args.step, pitch = c[k].pitch,
					velocity = math.clamp(c[k].velocity - (if i == 0 then 0 else 10) + math.random(-4, 4), 1, 127),
				})
			end
		end
		assert(#out > 0, "The pattern has no notes")
		q.notes = out
		kanade.set(p)
		return `{q.name} now has {#out} notes`
	end
end
error("Say in `pattern` which pattern has the chords")
