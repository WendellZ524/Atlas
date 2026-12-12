sealed class Fixture : IDisposable
{
    public string Root { get; } = Directory.CreateTempSubdirectory("atlas shell ").FullName;
    public void Dispose() => Directory.Delete(Root, true);
}
