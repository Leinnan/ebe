var failed = Shellcore.Generated.Types.TypesFixtures.Failures();
foreach (var failure in failed) System.Console.WriteLine(failure);
if (failed.Count == 0) System.Console.WriteLine("csharp types ok");
