using System.IO;
using Atlas.Scan;

static ulong Ref(int slot, int seq = 1) => ((ulong)seq << 48) | (uint)slot;
static MftName Name(int parent, string name, byte ns = 1, int seq = 1) => new(Ref(parent, seq), name, ns);
static MftRecord Node(int id, bool dir, long? bytes, params MftName[] names) =>
    new(Ref(id), 0, dir, false, bytes, names);
static MftRecord Root() => Node(5, true, null, Name(5, "."));
static MftSnapshot Build(params MftRecord[] rows) => MftTree.Build('q', rows, default);
static SpaceNode Find(SpaceNode root, params string[] names)
{
    foreach (string name in names) root = root.Children.Single(n => n.Name == name);
    return root;
}
static void Check(bool test, string reason)
{
    if (!test) throw new InvalidOperationException(reason);
}
static void Throws<T>(Action action) where T : Exception
{
    try { action(); }
    catch (T) { return; }
    throw new Exception($"Expected {typeof(T).Name}");
}

var core = new List<MftRecord>
{
    new(Ref(50), Ref(21), false, false, 8192, [Name(5, "四"), Name(5, "主文件")]),
    Node(37, false, 909, Name(36, "behind-junction")),
    Node(21, false, null, Name(5, "主文件"), Name(5, "SHORT~1.TXT", 2), Name(5, "主文件", 3),
        Name(20, "链接 A", 0), Name(22, "链接 B", 3)),
    Node(0, false, 999, Name(5, "$MFT-hidden")),
    Node(11, true, null, Name(5, "$Extend")),
    Node(30, true, null, Name(11, "reserved-child")),
    Node(31, false, 555, Name(30, "internal")),
    Node(32, false, 7, Name(30, "hidden"), Name(20, "visible")),
    Node(36, true, null, Name(5, "junction")) with { IsReparse = true },
    Node(38, false, 16, Name(5, "file-link")) with { IsReparse = true },
    Node(45, false, null, Name(5, "empty")),
    Node(47, false, 3, Name(5, "$MFT")),
    Node(20, true, null, Name(5, "资料")),
    Node(22, true, null, Name(5, "另一个")),
    Root(),
};
var snapshot = MftTree.Build('q', core, default);
var tree = snapshot.Result.Root;
Check(tree.Name == @"Q:\" && tree.Bytes == 4 * 8192 + 10, "logical length per visible hard-linked name");
Check(snapshot is { Files: 7, Directories: 3, Skipped: 2, Omitted: 0 }, "visible counts, skipped vs intentional metadata exclusion");
Check(Find(tree, "资料", "链接 A").FullPath == @"Q:\资料\链接 A", "Unicode full path from exact parent");
Check(Find(tree, "资料").Bytes == 8199 && Find(tree, "另一个").Bytes == 8192, "directory aggregation");
Check(Find(tree, "empty").Bytes == 0 && Find(tree, "$MFT").Bytes == 3, "empty stream and ordinary similar filename");
Check(Find(tree, "junction").IsSkipped && Find(tree, "junction").Children.Length == 0, "reparse directory stops traversal");
Check(snapshot.Result.Largest.Length == 7 && snapshot.Result.Largest.Take(4).All(n => n.Bytes == 8192),
    "Top files include each visible hard link");
Console.WriteLine("PASS full references, extension-before-base, Unicode, hard links, namespaces, reserved and reparse subtrees");

var broken = Build(Root(), Node(20, true, null, Name(5,"ok")), Node(21, false, 5, Name(5,"good")),
    Node(23, false, 101, Name(20,"stale",seq:2)),
    new MftRecord(Ref(24),Ref(21,2),false,false,7,[]),
    Node(80, true, null, Name(81,"a")), Node(81, true, null, Name(80,"b")), Node(82,false,12,Name(80,"cycle-child")),
    Node(90,false,17,Name(5,"dup")), Node(91,false,17,Name(5,"dup")),
    Node(92,false,5,Name(5,"..")), Node(93,false,2,Name(21,"not-a-directory")));
Check(broken.Omitted == 9 && broken.Files == 1 && broken.Result.Root.Bytes == 5 && broken.Result.Root.ReadError,
    $"isolated stale refs, cyclic/orphan links, malformed names and collisions: omitted {broken.Omitted}");
Throws<InvalidDataException>(() => Build(Node(20,true,null,Name(5,"missing-root"))));
Throws<InvalidDataException>(() => Build(Root(), Root() with { Reference = Ref(5,2) }));
Throws<InvalidDataException>(() => Build(Root(), Node(18,false,-1,Name(5,"negative"))));
Throws<InvalidDataException>(() => Build(Root(), Node(18,false,long.MaxValue,Name(5,"big")), Node(19,false,1,Name(5,"overflow"))));
Throws<InvalidDataException>(() => Build(Root(), Node(18,false,12,Name(5,"ambiguous-stream")),
    new MftRecord(Ref(25), Ref(18), false, false, 13, [])));
Console.WriteLine("PASS damaged data omissions, cycle termination, global corruption rejected");

var tied = new List<MftRecord> { Root(), Node(20,true,null,Name(5,"a")), Node(21,true,null,Name(5,"b")) };
for (int i = 0; i < 140; i++)
    tied.Add(Node(100+i,false,17,Name(20,$"file-{i:D3}"),Name(21,$"file-{i:D3}")));
var forward = MftTree.Build('Q', tied, default);
tied.Reverse();
var reverse = MftTree.Build('Q', tied, default);
Check(forward.Result.Largest.Length == 100 && forward.Result.Largest.Select(n => n.FullPath)
    .SequenceEqual(reverse.Result.Largest.Select(n => n.FullPath)), "tie ordering independent of input order");
Check(forward.Result.Largest[0].FullPath == @"Q:\a\file-000" && forward.Result.Largest[^1].FullPath == @"Q:\b\file-049",
    "Tie resolution by filename and ancestors");
Console.WriteLine("PASS deterministic global Top 100 across hard links");

var deep = new List<MftRecord> { Root() };
int parent = 5;
for (int i = 0; i < 2048; i++)
{
    deep.Add(Node(32+i,true,null,Name(parent,"d")));
    parent = 32+i;
}
deep.Add(Node(4000,false,9,Name(parent,"leaf")));
var nested = MftTree.Build('Q',deep,default);
Check(nested.Directories == 2048 && nested.Result.Root.Bytes == 9 && nested.Result.Largest.Single().Bytes == 9,
    "iterative deep aggregation");
using var cancel = new CancellationTokenSource();
IEnumerable<MftRecord> CancelDuringInput()
{
    yield return Root();
    cancel.Cancel();
    yield return Node(44,false,3,Name(5,"after-cancel"));
}
Throws<OperationCanceledException>(() => MftTree.Build('Q',CancelDuringInput(),cancel.Token));
Throws<OperationCanceledException>(() => MftTree.Build('Q',[],cancel.Token));
Console.WriteLine("PASS deep directory budget and cancellation while consuming lazy records");

IEnumerable<MftRecord> ProgressSample()
{
    yield return Root();
    for (int i = 0; i < 16_384; i++)
        yield return Node(16 + i, false, i, Name(5, $"file-{i}"));
}
var reports = new List<MftReadProgress>();
var measured = MftTree.Build('Q', ProgressSample(), default, new InlineProgress(reports.Add));
Check(reports.SequenceEqual([new MftReadProgress(16_384, false), new MftReadProgress(16_385, true)]) &&
      measured.Files == 16_384, "batched read progress and final count at the tree phase");
using var stopAtBatch = new CancellationTokenSource();
reports.Clear();
Throws<OperationCanceledException>(() => MftTree.Build('Q', ProgressSample(), stopAtBatch.Token,
    new InlineProgress(value => { reports.Add(value); stopAtBatch.Cancel(); })));
Check(reports.SequenceEqual([new MftReadProgress(16_384, false)]), "cancelled input never reports tree phase");
Console.WriteLine("PASS batched MFT read progress, final partial count, cancellation before tree phase");

sealed class InlineProgress(Action<MftReadProgress> report) : IProgress<MftReadProgress>
{
    public void Report(MftReadProgress value) => report(value);
}
