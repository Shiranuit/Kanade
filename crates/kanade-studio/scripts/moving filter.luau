-- Puts a filter on a track that opens and closes with the beat, and opens further when the sound is loud.
-- @track = ""  The track
-- @beats = 4  Beats for one round
local _, id = kanade.effect_add{ track = args.track, effect = "patch", patch = {
	name = "Moving filter",
	knobs = {
		{ name = "beats", value = args.beats, low = 0.25, high = 32 },
		{ name = "low", value = 350, low = 60, high = 2000 },
		{ name = "octaves", value = 3, low = 0, high = 6 },
		{ name = "follow", value = 1, low = 0, high = 4 },
	},
	parts = {
		{ name = "loud", part = "level", input = "input", attack = 0.01, release = 0.2 },
		{ name = "round", part = "value", value = "0.5 - 0.5 * cos(2 * pi * fract(beat / beats))" },
		{ name = "open", part = "slow", input = "low * up(octaves * round + follow * min(loud * 4, 1))", seconds = 0.02 },
		{ name = "l", part = "filter", shape = "low", input = "left", hz = "open", resonance = 0.35 },
		{ name = "r", part = "filter", shape = "low", input = "right", hz = "open", resonance = 0.35 },
	},
	out = "l", right = "r",
} }
return `The filter is effect [{id}] on {args.track}`
