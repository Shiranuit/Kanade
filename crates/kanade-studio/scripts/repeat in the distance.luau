-- Repeats the melody of a track a little later and much softer on a track of its own, as if someone answered from far away.
-- @track = ""  The track with the melody
-- @beats = 2  How much later
-- @softer = 0.45  How strong, from 0 to 1
-- @octave = 0  Octaves higher (1) or lower (-1)
local p = kanade.song()
local from
for _, t in p.tracks do
	if t.name == args.track or tostring(t.id) == tostring(args.track) then from = t end
end
assert(from, "Say in `track` which track has the melody")
assert(type(from.source) == "table" and from.source.instrument, "This track plays no notes")

local id = p.next_id
local function new() id += 1; return id - 1 end
local far = table.clone(from)
far.id, far.name = new(), from.name .. " far away"
far.gain_db, far.effects, far.solo = from.gain_db - 4, {}, false
table.insert(p.tracks, far)

local patterns, copies = {}, {}
for _, q in p.patterns do patterns[q.id] = q end
local count = 0
for _, c in table.clone(p.clips) do
	local q = c.track == from.id and c.content.pattern and patterns[c.content.pattern]
	if q then
		if not copies[q.id] then
			local x = table.clone(q)
			x.id, x.name, x.notes = new(), q.name .. " far away", {}
			for _, n in q.notes do
				local m = table.clone(n)
				m.velocity = math.max(1, math.floor(n.velocity * args.softer))
				m.pitch = n.pitch + 12 * args.octave
				if m.pitch >= 0 and m.pitch <= 127 then table.insert(x.notes, m) end
			end
			table.insert(p.patterns, x)
			copies[q.id] = x.id
		end
		local d = table.clone(c)
		d.id, d.track, d.start = new(), far.id, c.start + args.beats
		d.content = { type = "pattern", pattern = copies[q.id] }
		table.insert(p.clips, d)
		count += 1
	end
end
assert(count > 0, "Nothing is placed on this track")
p.next_id = id
kanade.set(p)
return `{from.name} is answered {count} times, {args.beats} beats later, by "{far.name}"`
