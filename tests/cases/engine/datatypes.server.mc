// Data types generated from luau-lsp's definitions: overloaded constructors, statics and
// operators, and members of classes outside the v1 allowlist.

let origin = CFrame();
let lifted = CFrame(Vector3(0, 10, 0));
let facing = CFrame(Vector3(0, 10, 0), Vector3.zero);
let spun = CFrame.Angles(0, math.pi, 0) * CFrame(1, 2, 3);
let size = UDim2.fromScale(0.5, 0.5);
let offset = UDim2(0, 10, 0, 20);
let byName = BrickColor("Bright red");
let byNumber = BrickColor(21);
let hue = Color3.fromHSV(0.5, 1, 1);
let tween = TweenInfo(1, Enum.EasingStyle.Quad);
let range = NumberRange(0, 10);
let dice = Random(42);
print(origin.Position, lifted.Y, facing.LookVector, spun.X, size.X.Scale, offset.Y.Offset);
print(byName.Name, byNumber.Number, hue.R, tween.Time, range.Max, dice.NextInteger(1, 6));

let part = Part();
part.Size = Vector3(4, 1, 2) * 2;
part.CFrame = spun;
part.BrickColor = byName;
print(part.Size.Magnitude, (part.Position - Vector3.one).Unit);

let folder = Folder();
folder.Name = "Things";
folder.Parent = workspace;
let light = PointLight();
light.Color = hue;
light.Range = range.Max;
light.Parent = part;
