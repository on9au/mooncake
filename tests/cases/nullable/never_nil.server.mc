// `?:` and `?.` on values that can't be nil, and `nil` comparisons that earlier checks decide,
// compile with a warning.

fn size(name: String?) -> Int {
    let text = name ?: return 0;
    if name == nil {
        print("no name");
    }
    text.len()
}

let n = 3;
let a = n ?: 0;
let s = "moon";
let l = s?.len();
let t = s!!;
print(a, l, size("ab"), size(nil), t);

// expect-output: 3	4	2	0	moon
