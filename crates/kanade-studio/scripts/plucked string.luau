-- Adds a plucked string: a short noise runs round in a delay as long as one swing of the string.
-- @name = "Strings, plucked"  Name of the track
-- @bright = 0.6  From 0 to 1
-- @ring = 0.7  How long it rings, from 0 to 1
return (kanade.track_add{ name = args.name, kind = "patch", patch = {
	name = "Plucked string",
	knobs = {
		{ name = "bright", value = args.bright, low = 0, high = 1 },
		{ name = "ring", value = args.ring, low = 0, high = 1 },
		{ name = "body", value = 0.3, low = 0, high = 1 },
	},
	parts = {
		{ name = "pluck", part = "envelope", attack = 0.0005, decay = 0.012, sustain = 0, release = 0.01 },
		{ name = "hand", part = "envelope", attack = 0.001, decay = 0.1, sustain = 1, release = 0.25 },
		{ name = "breath", part = "noise" },
		{ name = "finger", part = "filter", shape = "low", input = "breath * pluck", hz = "600 + 9000 * bright * velocity", resonance = 0 },
		{ name = "string", part = "delay", input = "finger", seconds = "1 / hz", feedback = "0.965 + 0.034 * ring", damping = "0.45 - 0.4 * bright", longest = 0.06 },
		{ name = "wood", part = "filter", shape = "band", input = "string", hz = 320, resonance = 0.5 },
	},
	out = "(string + wood * body) * hand * 2.2",
} })
