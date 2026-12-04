// `Unknown` values, such as a DataStore's, are narrowed by `is` tests of the built-in types.

fn coins(saved: Unknown) -> Int {
    if saved is Map<String, Unknown> {
        let value = saved["coins"];
        if value is Int {
            return value;
        }
    }
    0
}

fn names(saved: Unknown) -> Array<String> {
    let out: MutArray<String> = [];
    if saved !is Array<Unknown> {
        return out;
    }
    for item in saved {
        if item is String {
            out.push(item);
        }
    }
    out
}

fn kind(v: Unknown) -> String {
    if v == nil { return "nil"; }
    if v is Int { return "int"; }
    if v is Number { return "number"; }
    if v is String { return "string ${v.len()}"; }
    if v is Bool { return "bool"; }
    if v is Array<Unknown> { return "array of ${v.len()}"; }
    if v is Map<String, Unknown> { return "map"; }
    "other"
}

let saved: MutMap<String, Unknown> = MutMap();
saved["coins"] = 12;
let list: MutArray<Unknown> = ["a", 1, "b"];
print(coins(saved), coins(list), coins(5));
// expect-output: 12	0	0
print(names(list).len(), names(saved).len());
// expect-output: 2	0
print(kind(nil), kind(3), kind(2.5), kind("hey"), kind(true), kind(list), kind(saved));
// expect-output: nil	int	number	string 3	bool	array of 3	map
