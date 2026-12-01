// Values that may be nil where the flow analysis can't prove otherwise.

fn reassigned(s: String?, t: String?) -> Int {
    let mut x = s;
    if x != nil {
        x = t;
        return x.len();
    }
    0
}

fn assignedInLoop(s: String?) -> Int {
    let mut x = s;
    if x == nil {
        return 0;
    }
    let mut n = 0;
    while n < 3 {
        n += x.len();
        x = nil;
    }
    n
}

fn onlyOneBranch(s: String?, c: Bool) -> Int {
    if c && s != nil {
        print(s.len());
    }
    s.len()
}

fn loopWithBreak(xs: Array<String>) -> Int {
    let mut found: String? = nil;
    let mut i = 0;
    while found == nil {
        if i > 5 {
            break;
        }
        found = xs[i];
        i += 1;
    }
    found.len()
}

fn afterWhen(s: String?) -> Int {
    when s {
        nil => print("none"),
        else => print(s.len()),
    }
    s.len()
}

fn notNarrowedByOr(a: String?, b: String?) -> Int {
    if a != nil || b != nil {
        return a.len();
    }
    0
}

let x: Int? = nil;
let y = x + 1;
let mixed = x ?: "zero";
