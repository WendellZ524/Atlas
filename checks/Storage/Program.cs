using Atlas;
using Atlas.Storage;
using System.Buffers.Binary;
using System.Text;

static void Check(bool value, string name)
{
    if (!value) throw new InvalidDataException(name);
}

// Presentation checks for hardware configurations that may not be attached to the test machine.
var bridge = new StorageVolume("I", "SSD", "exFAT", 100, 80, 6, 2, "USB bridge", "USB",
    [new("USB bridge", "USB", "Unspecified", 0)]);
Check(bridge.Medium == "未知" && bridge.DeviceDetails.Contains("未提供"), "bridge and volume label are not media evidence");
var rotating = bridge with { Members = [new("Example HDD", "USB", "HDD", 5400)] };
Check(rotating.Medium == "HDD" && rotating.Connection == "USB" && rotating.DeviceDetails.Contains("RPM"), "independent medium and bus");
Check(new PhysicalMember("Example HDD", "SATA", "Unspecified", uint.MaxValue).Kind == "HDD", "unknown rotational speed of rotating media");
var pool = bridge with { Bus = "Spaces", Members = [new("member-A", "SATA", "SSD", 0), new("member-B", "SATA", "HDD", 7200)] };
Check(pool.Medium == "存储空间" && pool.DeviceDetails.Contains("member-B"), "pool member mapping");
var identify = new byte[512];
identify[0] = 0x40;
var modelBytes = Encoding.ASCII.GetBytes("Test model".PadRight(40));
for (int i = 0; i < modelBytes.Length; i++) identify[54 + (i ^ 1)] = modelBytes[i];
foreach (var (word, expected) in new (ushort, string)[] { (0, "未知"), (1, "SSD"), (1024, "未知"), (5400, "HDD"), (65535, "未知") })
{
    BinaryPrimitives.WriteUInt16LittleEndian(identify.AsSpan(434), word);
    var parsed = BridgeIdentity.Parse(identify);
    Check(parsed?.Model == "Test model" && parsed.Media == expected, $"ATA rotation word {word}");
}
Check(BridgeIdentity.Parse(identify.AsSpan(0, 511)) == null, "ignore truncated ATA descriptor");

var result = await DiskInventory.ReadAsync();
Check(result.Notice == null, "native inventory query: " + result.Notice);
var systemLetter = Path.GetPathRoot(Environment.SystemDirectory)![..1];
var system = result.Volumes.Single(volume => volume.Letter.Equals(systemLetter, StringComparison.OrdinalIgnoreCase));
Check(system.Size > 0 && system.Free <= system.Size && system.FileSystem.Length > 0, "system volume sizes and format");
Check(result.Volumes.Select(v => v.Letter).Distinct().Count() == result.Volumes.Length, "one entry per volume letter");
foreach (var volume in result.Volumes)
    Console.WriteLine($"{volume.Letter}: {volume.Mapping}, {volume.Connection}, {volume.DeviceModel}, {volume.Medium}, {volume.MediaSource} [{string.Join(", ", volume.Members.Select(m => m.Description))}]");
Console.WriteLine("PASS live storage query, virtual pool and unknown-media handling");
