-- Adds a bell: waves that make each other sway, which gives the uneven tones of glass and metal.
-- @name = "Bell"  Name of the track
return (kanade.track_add{ name = args.name, kind = "patch", patch = {
	name = "Glass bell",
	knobs = {
		{ name = "metal", value = 0.4, low = 0, high = 1 },
		{ name = "ratio", value = 3.53, low = 1, high = 9 },
	},
	parts = {
		{ name = "ring", part = "envelope", attack = 0.001, decay = 2.4, sustain = 0, release = 1.6 },
		{ name = "strike", part = "envelope", attack = 0.001, decay = 0.35, sustain = 0, release = 0.2 },
		{ name = "sway", part = "wave", shape = "sine", hz = "hz * ratio" },
		{ name = "tone", part = "wave", shape = "sine", hz = "hz", turn = "sway * strike * metal * (0.3 + velocity)" },
		{ name = "shine", part = "wave", shape = "sine", hz = "hz * 2.76" },
	},
	out = "(tone * ring + shine * strike * 0.25) * velocity",
	right = "(tone * ring + shine * strike * 0.35) * velocity",
} })
