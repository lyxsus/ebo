const programs = {
  cinema: `# One ticket per person. The cinema charges once per booking.
friends = 4.
ticket = 9.
bookingFee = 2.
budget = 40.

total = friends * ticket + bookingFee.
left = budget - total.
canGo = total <= budget.`,

  pizza: `:: = <https://example.org/menu/>.
menu = graph {
    garden { size large; topping olives, peppers }.
    sunset { size small; topping olives }.
    ember { size large; topping peppers }.
}.

order = pattern(?pizza) {
    ?pizza size large.
    ?pizza topping olives.
}.
choices = match(snapshot(menu), order).`,

  keys: `:: = <https://example.org/keys/>.
drawers = graph {
    hall { holds keys, gloves }.
    desk holds pen.
}.
moved = (drawers - graph { hall holds keys. })
      | graph { desk holds keys. }.

where = pattern(?drawer) { ?drawer holds keys. }.
before = match(snapshot(drawers), where).
after = match(snapshot(moved), where).`,

  ferry: `:: = <https://example.org/ferry/>.
routes = graph {
    town boat island.
    island boat beach.
    beach boat town.
    fort boat lighthouse.
}.
visit(stops) = union(singleton(town), successors(routes, stops, boat)).
dayTrips = fixpoint(visit).`,

  bakery: `# The baker sells only full boxes.
guests = 14.
orders = solve(
    (?small in 0 .. 4) & (?large in 0 .. 4)
    & (4 * ?small + 6 * ?large == guests)
).`,

  cab: `# Three friends share one cab and split the fare equally.
fare = 24.
people = 3.
each = (fare + ?tip) / people.

estimate = reduce(each).
finalShare = reduce(estimate, tip: 6).`,

  groceries: `:: = <https://example.org/grocer/>.
basket = keyed([apples, pears], [2, 1]).
prices = keyed([pears, apples], [4, 1]).

receipt = dot(values(basket), values(prices)).
inBasketOrder = align(prices, keys(basket)).
correctTotal = dot(basket, inBasketOrder).`,

  cafe: `# Minutes spent waiting for coffee at two counters.
front = [2, 2, 2].
back = [8].
average(times) = sum(times) / length(times).

byCounter = (average(front) + average(back)) / 2.
byCustomer = (sum(front) + sum(back)) / (length(front) + length(back)).`,
}

export const nextSteps = {
  cinema: ['ref/numbers', 'Calculate a whole shopping basket'],
  pizza: ['queries/witnesses.ebo', 'Require both topics on one paper'],
  keys: ['queries/what-if.ebo', 'Compare two versions of a shortlist'],
  ferry: ['queries/recursion.ebo', 'Investigate a road that leads to itself'],
  bakery: ['math/search.ebo', 'Check whether a search finished'],
  cab: ['math/reduction.ebo', 'Resume a calculation in stages'],
  groceries: ['neural/axes.ebo', 'Catch the same mistake in a model score'],
  cafe: ['neural/attention.ebo', 'Combine two attention outputs'],
}

export const stories = Object.fromEntries(
  Object.entries(programs).map(([name, source]) => [
    'stories/' + name,
    { path: name + '.ebo', source, mode: 'program', host: 'none' },
  ]),
)
