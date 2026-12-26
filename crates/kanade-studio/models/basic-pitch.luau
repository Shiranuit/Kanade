-- Hears the notes in any sound: a hummed tune, a piano, a whole band (less exactly). Slides and vibrato are kept.
-- @onset = 0.5  How sure it must be that a note begins, 0 to 1. Lower finds more notes
-- @steady = 0.3  How sure it must be that a note goes on, 0 to 1. Lower makes notes longer
-- @shortest = 0.12  Seconds. Shorter notes are left out
-- @one = false  Only one note at a time, for a voice or a flute
-- @lowest = "A0"  Notes below are left out
-- @highest = "C8"  Notes above are left out

-- The way from what the model gives to notes follows Spotify's Basic Pitch (Apache-2.0).
local RATE, HOP, WINDOW, ROWS, EDGE, KEYS = 22050, 256, 43844, 172, 15, 88
local STEP = WINDOW - 2 * EDGE * HOP
local sound, count = kanade.sound(RATE)
local lead = EDGE * HOP

-- What is there, moment by moment: whether a note begins, goes on, and its exact pitch in thirds of a semitone.
local begins, holds, bends, times = {}, {}, {}, {}
local windows = math.max(1, math.ceil((count + lead) / STEP))
for w = 0, windows - 1 do
	local part = buffer.create(WINDOW * 4)
	local from = w * STEP - lead
	local skip = math.max(0, -from)
	local n = math.min(WINDOW - skip, count - (from + skip))
	if n > 0 then buffer.copy(part, skip * 4, sound, (from + skip) * 4, n * 4) end
	local out = kanade.run({ { shape = { 1, WINDOW, 1 }, data = part } })
	-- Told apart by their sizes and order: beginnings, notes, and the fine picture.
	for r = EDGE, ROWS - EDGE - 1 do
		local at = w * STEP + (r - EDGE) * HOP
		if at < count then
			table.insert(times, at / RATE)
			local b, h = {}, {}
			for k = 0, KEYS - 1 do
				b[k] = buffer.readf32(out[1].data, (r * KEYS + k) * 4)
				h[k] = buffer.readf32(out[2].data, (r * KEYS + k) * 4)
			end
			table.insert(begins, b)
			table.insert(holds, h)
			table.insert(bends, { out[3].data, r })
		end
	end
	kanade.tell(0.9 * (w + 1) / windows)
end
local n = #times
if n < 4 then return { notes = {} } end

local low, high = kanade.pitch(args.lowest) - 21, kanade.pitch(args.highest) - 21
-- A sudden growth is a beginning too.
local most, growth, top = 0, {}, 1e-9
for i = 1, n do
	growth[i] = {}
	for k = 0, KEYS - 1 do
		most = math.max(most, begins[i][k])
		local d = i > 2 and math.min(holds[i][k] - holds[i - 1][k], holds[i][k] - holds[i - 2][k]) or 0
		growth[i][k] = math.max(0, d)
		top = math.max(top, growth[i][k])
	end
end
for i = 1, n do for k = 0, KEYS - 1 do begins[i][k] = math.max(begins[i][k], growth[i][k] / top * most) end end

local left = {}
for i = 1, n do left[i] = table.clone(holds[i]); left[i][0] = holds[i][0] end
local PATIENCE = 11
local least = math.max(2, args.shortest * RATE / HOP)
local notes = {}
local function clear(i, k) for q = math.max(0, k - 1), math.min(KEYS - 1, k + 1) do left[i][q] = 0 end end
local function add(a, b, k)
	if b - a <= least then return end
	local sum = 0
	for i = a, b - 1 do sum += holds[i][k] end
	table.insert(notes, { a = a, b = b, key = k, loud = sum / (b - a) })
end
for i = n - 1, 2, -1 do
	for k = math.max(0, low), math.min(KEYS - 1, high) do
		local v = begins[i][k]
		if v >= args.onset and v > begins[i - 1][k] and v > begins[i + 1][k] then
			local e, quiet = i + 1, 0
			while e < n and quiet < PATIENCE do
				quiet = left[e][k] < args.steady and quiet + 1 or 0
				e += 1
			end
			e -= quiet
			if e - i > least then
				add(i, e, k)
				for q = i, e - 1 do clear(q, k) end
			end
		end
	end
end
-- What still sounds without a clear beginning, the strongest first.
local rest = {}
for i = 1, n do for k = math.max(0, low), math.min(KEYS - 1, high) do if left[i][k] > args.steady then table.insert(rest, { left[i][k], i, k }) end end end
table.sort(rest, function(x, y) return x[1] > y[1] end)
for _, x in rest do
	local bi, bk = x[2], x[3]
	if left[bi][bk] == 0 then continue end
	local ends = {}
	for _, way in { 1, -1 } do
		local i, quiet = bi + way, 0
		while i > 1 and i < n and quiet < PATIENCE do
			quiet = left[i][bk] < args.steady and quiet + 1 or 0
			clear(i, bk)
			i += way
		end
		ends[way] = i - way * quiet
	end
	clear(bi, bk)
	add(math.max(1, ends[-1] + 1), ends[1], bk)
end
table.sort(notes, function(x, y) return x.a == y.a and x.key < y.key or x.a < y.a end)

if args.one then
	-- A note ends where the next begins, even if it still rings. One that lies within a louder one is only its colour.
	local kept = {}
	for _, x in notes do
		local last = kept[#kept]
		if last and x.a < last.b - 2 then
			local together = x.a - last.a <= least
			if x.b <= last.b + 2 and x.loud <= last.loud * (together and 1 or 0.9) then continue end
			if together then
				if x.loud > last.loud then kept[#kept] = x end
				continue
			end
			last.b = x.a
		end
		table.insert(kept, x)
	end
	notes = kept
end

-- How the pitch moves within a note, in semitones.
local function line(x)
	local l = {}
	for i = x.a, x.b - 1 do
		local data, r = bends[i][1], bends[i][2]
		local middle = x.key * 3
		local best, at = 0, middle
		for q = math.max(0, middle - 5), math.min(KEYS * 3 - 1, middle + 5) do
			local v = buffer.readf32(data, (r * KEYS * 3 + q) * 4)
			if v > best then best, at = v, q end
		end
		local sum, all = 0, 1e-9
		for q = math.max(0, at - 1), math.min(KEYS * 3 - 1, at + 1) do
			local v = buffer.readf32(data, (r * KEYS * 3 + q) * 4)
			sum += v * q
			all += v
		end
		table.insert(l, (sum / all - middle) / 3)
	end
	return l
end

local loudest = 1e-9
for _, x in notes do loudest = math.max(loudest, x.loud) end
local found = {}
for _, x in notes do
	local note = { start = times[x.a], length = (x.b - x.a) * HOP / RATE, pitch = x.key + 21, strength = 0.35 + 0.6 * x.loud / loudest }
	local l = line(x)
	local m = #l
	if m >= 16 then
		-- The middle of the note is its pitch. Where it comes from is a slide.
		local rest, c = 0, 0
		for i = m // 3, m do rest += l[math.max(1, i)]; c += 1 end
		rest /= c
		local from = (l[1] + l[2] + l[3]) / 3 - rest
		if math.abs(from) > 0.6 then
			local i = 1
			while i < m and math.abs(l[i] - rest) > math.abs(from) * 0.2 do i += 1 end
			note.from, note.slide = from, i * HOP / RATE
		end
		-- Even turns around it are vibrato.
		local sum, turns, over = 0, 0, l[m // 3 + 1] > rest
		for i = m // 3 + 1, m do
			sum += (l[i] - rest) ^ 2
			if (l[i] > rest) ~= over then turns += 1; over = not over end
		end
		local depth, speed = math.sqrt(2 * sum / c), turns / 2 / (c * HOP / RATE)
		if depth > 0.12 and depth < 1.5 and speed > 3 and speed < 9 then note.vibrato, note.speed = depth * 100, speed end
	end
	table.insert(found, note)
end
return { notes = found }
