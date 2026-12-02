// `break` and `continue` can't leave a lambda, and its parameter names must differ.

for item in [1, 2] {
    let stop = || {
        break;
    };
    let skip = || {
        continue;
    };
    let inner = || {
        while true {
            break;
        }
    };
}
let same = |a: Int, a: Int| a;
