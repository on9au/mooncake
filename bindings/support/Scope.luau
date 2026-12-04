--!strict
-- The runtime of mooncake's scopes, written by hand and copied into each project that uses them.
-- Do not edit.

export type Scope = {
	items: { any },
	destroyed: boolean,
	add: <T>(self: Scope, value: T) -> T,
	destroy: (self: Scope) -> (),
	Destroy: (self: Scope) -> (),
}

local Scope = {}
Scope.__index = Scope

-- A scope that ends when it's destroyed.
function Scope.new(): Scope
	return (setmetatable({ items = {}, destroyed = false }, Scope) :: any) :: Scope
end

-- Owns `value`, cleaned up when the scope ends: a function is called, a connection disconnected,
-- and anything else destroyed.
function Scope.own<T>(self: Scope, value: T): T
	if self.destroyed then
		error("this scope has already ended", 2)
	end
	table.insert(self.items, value)
	return value
end

-- Ends the scope, cleaning up what it owns, last owned first. Calling it again does nothing.
function Scope.destroy(self: Scope)
	if self.destroyed then
		return
	end
	self.destroyed = true
	local items = self.items
	for i = #items, 1, -1 do
		local item = items[i]
		items[i] = nil
		local kind = typeof(item)
		if kind == "function" then
			(item :: any)()
		elseif kind == "RBXScriptConnection" then
			(item :: any):Disconnect()
		else
			(item :: any):Destroy()
		end
	end
end

Scope.add = Scope.own
Scope.Destroy = Scope.destroy

-- Ends the scope when `instance` is destroyed, and for a player or a character, when the player
-- leaves or the character is replaced.
function Scope.bindTo(self: Scope, instance: Instance)
	Scope.own(self, instance.Destroying:Connect(function()
		Scope.destroy(self)
	end))
	local Players = game:GetService("Players")
	local player: Player? = if instance:IsA("Player")
		then instance
		else Players:GetPlayerFromCharacter(instance :: any)
	if player == nil then
		return
	end
	Scope.own(self, Players.PlayerRemoving:Connect(function(leaving: Player)
		if leaving == player then
			Scope.destroy(self)
		end
	end))
	if player ~= instance then
		Scope.own(self, player.CharacterRemoving:Connect(function(character: Model)
			if character == instance then
				Scope.destroy(self)
			end
		end))
	end
end

-- `Scope.until(instance)`: a scope that also ends when `instance` does.
function Scope.bound(instance: Instance): Scope
	local scope = Scope.new()
	Scope.bindTo(scope, instance)
	return scope
end

return Scope
