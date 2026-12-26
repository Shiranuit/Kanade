-- Takes a finished piece apart into drums, bass, voice and the rest, each as a sound file of its own.
-- @only = ""  Just one of them: drums, bass, other or vocals

-- How the pieces are cut and joined follows Demucs by Meta (MIT).
local RATE, LONG = 44100, 343980
local NAMES = { "drums", "bass", "other", "vocals" }
local OVER = LONG // 4
local STEP = LONG - OVER
if args.only ~= "" and not table.find(NAMES, args.only) then error("`only` must be drums, bass, other or vocals") end
local left, right, count = kanade.sound(RATE, true)

local sum, square = 0, 0
for i = 0, (count - 1) * 4, 4 do
	local v = (buffer.readf32(left, i) + buffer.readf32(right, i)) * 0.5
	sum += v
	square += v * v
end
local mean = sum / count
local size = math.sqrt(math.max(0, square / count - mean * mean)) + 1e-8

local made = {}
for k, name in NAMES do
	if args.only == "" or args.only == name then made[k] = { buffer.create(count * 4), buffer.create(count * 4) } end
end
local pieces = math.max(1, math.ceil((count - OVER) / STEP))
for p = 0, pieces - 1 do
	local from = p * STEP
	local n = math.min(LONG, count - from)
	local part = buffer.create(LONG * 8)
	for side, x in { left, right } do
		local base = (side - 1) * LONG * 4
		for i = 0, (n - 1) * 4, 4 do buffer.writef32(part, base + i, (buffer.readf32(x, from * 4 + i) - mean) / size) end
	end
	local out = kanade.run({ { shape = { 1, 2, LONG }, data = part } })[1].data
	for k, pair in made do
		for side, x in pair do
			local base = ((k - 1) * 2 + side - 1) * LONG * 4
			for i = 0, n - 1 do
				-- Where two pieces meet, one fades into the other.
				local w = 1
				if p > 0 and i < OVER then w = (i + 0.5) / OVER end
				if p < pieces - 1 and i >= STEP then w = 1 - (i - STEP + 0.5) / OVER end
				local at = (from + i) * 4
				buffer.writef32(x, at, buffer.readf32(x, at) + w * (buffer.readf32(out, base + i * 4) * size + mean / 4))
			end
		end
	end
	kanade.tell((p + 1) / pieces)
end
for k, pair in made do kanade.give(NAMES[k], RATE, pair[1], pair[2]) end
return {}
