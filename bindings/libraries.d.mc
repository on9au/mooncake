// Roblox libraries, written by hand (DESIGN.md §5). The data types and classes are generated
// into `engine.d.mc`.

@global extern namespace Roblox {
    /// The task scheduler.
    namespace task {
        /// Waits for `seconds`, at least one frame, and returns how long it waited.
        @yields fn wait(seconds: Number = 0) -> Number;
        /// Runs `callback` in a new thread after `seconds`.
        fn delay(seconds: Number, callback: fn() yields);
        // `task.spawn` and `task.defer` wait for structured concurrency: `spawn` and `defer` are
        // reserved words.
    }

    /// An engine event. Its type arguments are the values it passes to its listeners:
    /// `Signal<Player>`, or `Signal` for an event that passes none.
    @luau_name("RBXScriptSignal")
    class Signal<..T> {
        /// Calls `listener` each time the event fires, until the connection is disconnected.
        /// Each call runs in its own thread, so the listener may wait.
        fn Connect(listener: fn(..T) yields) -> Connection;
        /// Calls `listener` the next time the event fires, and only then.
        fn Once(listener: fn(..T) yields) -> Connection;
        /// Waits until the event fires, and returns the value it passes, if any.
        @yields fn Wait() -> ..T;
    }

    /// The link between an event and a listener, from `Signal.Connect`.
    @luau_name("RBXScriptConnection")
    class Connection {
        /// Whether the listener is still connected.
        let Connected: Bool;
        /// Disconnects the listener, which isn't called again.
        fn Disconnect();
    }
}
