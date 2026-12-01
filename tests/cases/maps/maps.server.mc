// Maps: creation from the expected type, reads that may miss, writes and iteration.

let ages: MutMap<String, Int> = MutMap();
ages["ann"] = 31;
ages["bob"] = 27;
print(ages["ann"], ages["cy"], ages.containsKey("bob"));
ages.remove("bob");
print(ages.containsKey("bob"), ages.keys().len(), ages.values()[0]);
for (name, age) in ages {
    print("${name} is ${age}");
}
let view: Map<String, Number> = ages;
print(view.containsKey("ann"));
ages.clear();
print(ages.keys().len());

// expect-output: 31	nil	true
// expect-output: false	1	31
// expect-output: ann is 31
// expect-output: true
// expect-output: 0
