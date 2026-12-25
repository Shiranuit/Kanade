-- Writes the song to a sound file once in each key. Needs leave to use files.
-- @path = ""  Where to, such as C:/Music/song.wav
-- @steps = "0 2 4 5 7"  Half tones up from the song, separated by spaces
local stem, ending = string.match(args.path, "^(.*)%.(%w+)$")
assert(stem, "Give `path` with an ending, such as .wav")
local names = {}
for word in string.gmatch(tostring(args.steps), "%-?%d+") do
	local n = tonumber(word)
	local p = kanade.song()
	local moved = {}
	for _, t in p.tracks do
		local i = type(t.source) == "table" and t.source.instrument
		-- Drum kits have another sound on each key, so they stay.
		if i and not (i.type == "sound_font" and i.bank == 128) and not (i.type == "sampler" and #i.zones > 1 and i.zones[1].low_key == i.zones[1].high_key) then moved[t.id] = true end
	end
	local patterns = {}
	for _, c in p.clips do
		if moved[c.track] and c.content.pattern then patterns[c.content.pattern] = true end
	end
	for _, q in p.patterns do
		if patterns[q.id] then for _, x in q.notes do x.pitch = math.clamp(x.pitch + n, 0, 127) end end
	end
	local before = kanade.song()
	kanade.set(p)
	local file = `{stem} {if n < 0 then "" else "+"}{n}.{ending}`
	kanade.export{ path = file, overwrite = true }
	kanade.set(before)
	table.insert(names, file)
end
assert(#names > 0, "Give `steps`")
return "Wrote " .. table.concat(names, ", ")
