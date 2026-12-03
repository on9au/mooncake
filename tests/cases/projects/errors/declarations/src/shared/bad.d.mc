@require("ReplicatedStorage.Packages.Bad")

// `@global` and `@require` on a declaration aren't for user declaration files.
@global extern namespace Everywhere {
    fn f();
}

@require("ReplicatedStorage.Other")
extern fn g();
