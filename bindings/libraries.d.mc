// Roblox libraries, written by hand (DESIGN.md §5). The data types and classes are generated
// into `engine.d.mc`.

@global extern namespace Roblox {
    /// The task scheduler.
    namespace task {
        /// Waits for `seconds`, at least one frame, and returns how long it waited.
        @yields fn wait(seconds: Number = 0) -> Number;
    }
}
