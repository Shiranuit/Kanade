-- Finds the beats of a piece, where its bars begin, and its tempo, even when the tempo moves.

-- How the pieces are cut and joined follows Beat This! by Foscarin, Schlüter and Widmer (MIT).
local RATE, FRAMES, ROWS, CHUNK, EDGE = 22050, 50, 128, 1500, 6
local sound, count = kanade.sound(RATE)
if count < RATE then error("Give it at least a second of sound") end
local picture = kanade.run({ { shape = { count }, data = sound } }, "logmel.onnx")[1]
local n = picture.shape[1]

local starts = {}
local step = CHUNK - 2 * EDGE
for s = -EDGE, n - EDGE - 1, step do table.insert(starts, s) end
-- The last piece is moved back rather than being short.
if n > step then starts[#starts] = n - (CHUNK - EDGE) end
local beat, bar = table.create(n, -1000), table.create(n, -1000)
for c = #starts, 1, -1 do
	local from = starts[c]
	local a, b = math.max(0, from), math.min(n, from + CHUNK)
	local before, after = math.max(0, -from), math.clamp(from + CHUNK - n, 0, EDGE)
	local long = before + (b - a) + after
	local part = buffer.create(long * ROWS * 4)
	buffer.copy(part, before * ROWS * 4, picture.data, a * ROWS * 4, (b - a) * ROWS * 4)
	local out = kanade.run({ { shape = { 1, long, ROWS }, data = part } }, "beat_this.onnx")
	for i = EDGE, long - EDGE - 1 do
		local at = from + i
		if at >= 0 and at < n then
			beat[at + 1] = buffer.readf32(out[1].data, i * 4)
			bar[at + 1] = buffer.readf32(out[2].data, i * 4)
		end
	end
	kanade.tell((#starts - c + 1) / #starts)
end

-- Clear peaks only. Two side by side are one.
local function peaks(x)
	local l = {}
	for i = 1, n do
		local top = x[i] > 0
		for j = math.max(1, i - 3), math.min(n, i + 3) do top = top and x[j] <= x[i] end
		if top then
			if #l > 0 and i - 1 - l[#l] * FRAMES <= 1.01 then l[#l] = (l[#l] + (i - 1) / FRAMES) / 2 else table.insert(l, (i - 1) / FRAMES) end
		end
	end
	return l
end
local beats, first = peaks(beat), {}
if #beats < 2 then return { found = "No beat. It may be free, or too quiet" } end
for _, t in peaks(bar) do
	local best = 1
	for i, b in beats do if math.abs(b - t) < math.abs(beats[best] - t) then best = i end end
	first[best] = true
end

local gaps = {}
for i = 2, #beats do table.insert(gaps, beats[i] - beats[i - 1]) end
local sorted = table.clone(gaps)
table.sort(sorted)
local middle = sorted[(#sorted + 1) // 2]
-- A line through all beats of the usual distance is finer than one distance.
local sum, all = 0, 0
for _, g in gaps do if math.abs(g / middle - 1) < 0.1 then sum += g; all += 1 end end
local counts, last = {}, nil
local bars = {}
for i, t in beats do
	if first[i] then
		if last then counts[i - last] = (counts[i - last] or 0) + 1 end
		last = i
		table.insert(bars, math.round(t * 100) / 100)
	end
end
local per, most = nil, 0
for k, c in counts do if c > most then per, most = k, c end end
local bpm = math.round(600 * all / sum) / 10
return {
	bpm = bpm,
	-- Fast and slow pulses can both be felt as the beat.
	could_also_be = bpm > 140 and bpm / 2 or bpm < 75 and bpm * 2 or nil,
	steady = math.round(100 * all / #gaps) / 100,
	beats_in_a_bar = per,
	bars = bars,
	beats = beats,
}
