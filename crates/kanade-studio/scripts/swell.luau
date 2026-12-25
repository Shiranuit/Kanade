-- Lets a track grow louder and fall again, with a smooth curve.
-- @track = ""  The track
-- @from = 0  Where it begins, in beats
-- @to = 16  Where it ends
-- @low = -18  Level at the edges, in dB
-- @high = 0  Level at the top, in dB
-- @top = 0.6  Where the top lies, from 0 to 1
local points = kanade.curve(args.from, args.to, 0.5, function(x)
	local y = if x < args.top then x / args.top else (1 - x) / math.max(1 - args.top, 0.001)
	y = 0.5 - 0.5 * math.cos(math.pi * math.clamp(y, 0, 1))
	return args.low + (args.high - args.low) * y
end)
kanade.automation_set{ what = "track_gain", of = args.track, points = points }
return `{args.track} swells from beat {args.from} to {args.to}`
