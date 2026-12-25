-- Spreads a number of beats as evenly as possible over a number of steps. Many dances of the world are made this way: 3 in 8, 5 in 8, 7 in 16.
-- @track = ""  The track that plays it
-- @hits = 5  How many
-- @steps = 16  Over how many steps
-- @step = 0.25  Beats in a step
-- @turn = 0  Begins this many steps later
-- @note = "C2"  What is played
-- @bars = 4  How many times
-- @at = 0  Where it begins, in beats
local parts, before = {}, -1
for i = 0, args.steps - 1 do
	local now = math.floor(i * args.hits / args.steps)
	table.insert(parts, if now ~= before then (if i == 0 then "X" else "x") else ".")
	before = now
end
local text = ""
for i = 0, args.steps - 1 do text ..= parts[(i - args.turn) % args.steps + 1] end
local at = {}
for i = 0, args.bars - 1 do table.insert(at, args.at + i * args.steps * args.step) end
kanade.pattern_write{ parts = { {
	pattern = `{args.hits} in {args.steps}`, track = args.track, at = at,
	drums = { [args.note] = text }, step = args.step, length = args.steps * args.step,
} } }
return text
