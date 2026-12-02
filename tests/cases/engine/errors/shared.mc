// A module without a `[contexts]` mapping is shared: it may use only members that exist on both
// sides.

pub fn greet() -> String {
    "hi ${Players.LocalPlayer.Name}"
}

pub fn respawn(player: Player) yields {
    await player.LoadCharacterAsync();
}
