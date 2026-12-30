// Drives the generated `NotesCore` against a local feed server, whose base URL is the argument.

using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using Shellcore.Generated.Notes;
using Shellcore.Runtime;

static void Check(bool condition, string message)
{
    if (condition) return;
    Console.Error.WriteLine($"ASSERTION FAILED: {message}");
    Environment.Exit(1);
}

if (args.Length != 1) Check(false, "usage: harness <server URL>");
var server = args[0];
var failures = NotesFixtures.Failures();
Check(failures.Count == 0, string.Join("\n", failures));

// stands for the UI thread: work posted to it runs while Wait runs
var queue = new QueueContext();
SynchronizationContext.SetSynchronizationContext(queue);

void Wait(string what, Func<bool> condition)
{
    var end = DateTime.UtcNow.AddSeconds(5);
    while (!condition())
    {
        Check(DateTime.UtcNow < end, $"timed out waiting for {what}");
        queue.RunOne(TimeSpan.FromMilliseconds(10));
    }
}

var directory = Path.Combine(Path.GetTempPath(), $"shellcore_cs_{Environment.ProcessId}");
var effects = new Effects();
var errors = new List<string>();
var resets = new List<string>();
using (var core = new NotesCore(effects, new ShellcoreConfig { StorageDir = directory, Record = true }))
{
    core.OnError = errors.Add;
    core.OnReset = resets.Add;

    core.Send(new NotesEvent.Launch());
    Check(core.View.Status == "Launched", $"expected Launched, got {core.View.Status}");
    core.Send(new NotesEvent.AddNote("Alpha", "First note"));
    core.Send(new NotesEvent.AddNote("Beta", "Second note"));
    Check(core.View.Notes.Count == 2, "expected 2 notes");
    core.Send(new NotesEvent.EditNote(2, "Beta Updated"));
    Check(core.View.Notes[1].Title == "Beta Updated", "expected Beta Updated");
    Check(core.View.Notes[0].Title == "Alpha", "expected Alpha to stay");

    core.Send(new NotesEvent.Configure("not a url"));
    core.Send(new NotesEvent.RefreshFeed());
    Wait("the URL to be refused", () => core.View.Status == "Feed error");

    core.Send(new NotesEvent.Configure(server));
    core.Send(new NotesEvent.RefreshFeed());
    Wait("the feed", () => core.View.Notes.Count == 3);
    Check(core.View.Notes[2].Body == "Remote body", "expected Remote body");
    Check(core.View.Status == "Synced (200)", $"unexpected status {core.View.Status}");

    core.Send(new NotesEvent.SaveCount());
    Wait("the store", () => core.View.LastMessage == "saved");
    core.Send(new NotesEvent.StartTimer(15));
    Wait("the timer", () => core.View.TimerDone);

    core.Send(new NotesEvent.ConnectFeed());
    Wait("the live feed", () => core.View.Connected && core.View.LastMessage == "hello");
    core.Send(new NotesEvent.DisconnectFeed());
    Check(!core.View.Connected, "expected the feed to be disconnected");

    core.Send(new NotesEvent.Share(1));
    Wait("the share", () => core.View.LastMessage == "shared 1");
    Check(effects.Toasts.Count == 1 && effects.Toasts[0] == "shared 1", "expected one toast");

    core.Send(new NotesEvent.Watch());
    Wait("the watched text", () => core.View.LastMessage == "two");
    core.Send(new NotesEvent.Unwatch());
    Wait("the watch to stop", () => effects.Stopped);

    Check(errors.Count == 0, string.Join("\n", errors));
    core.Send(new NotesEvent.TriggerPanic());
    Check(resets.Count == 1 && resets[0].Contains("intentional proof-app panic"), "expected one reset");
    Check(core.View.Notes.Count == 0, "expected no notes after the reset");
    Check(core.CrashRecording().Length > 0, "expected the recording of the crash");
    core.Send(new NotesEvent.Launch());
    Check(core.View.Status == "Launched", "expected Launched after the reset");
}

try { Directory.Delete(directory, true); } catch (IOException) { }
Console.WriteLine("csharp harness ok");

sealed class Effects : INotesEffects
{
    public List<string> Toasts { get; } = new();
    public bool Stopped { get; private set; }

    public async Task<bool> Share(NotesShare request, CancellationToken token)
    {
        await Task.Yield();
        return request.Text == "Alpha";
    }

    public void Toast(NotesToast request) => Toasts.Add(request.Message);

    public async Task Watch(NotesWatch request, Action<string> reply, CancellationToken token)
    {
        reply("one");
        reply("two");
        try
        {
            await Task.Delay(Timeout.Infinite, token);
        }
        catch (OperationCanceledException)
        {
            Stopped = true;
        }
    }
}

sealed class QueueContext : SynchronizationContext
{
    private readonly BlockingCollection<(SendOrPostCallback Work, object? State)> _queue = new();

    public override void Post(SendOrPostCallback work, object? state) => _queue.Add((work, state));

    public void RunOne(TimeSpan wait)
    {
        if (_queue.TryTake(out var item, wait)) item.Work(item.State);
    }
}
