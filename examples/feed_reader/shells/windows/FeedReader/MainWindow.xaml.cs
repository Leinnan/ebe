using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Shellcore.Generated.Reader;
using Shellcore.Runtime;
using Windows.ApplicationModel.DataTransfer;

namespace FeedReader;

/// <summary>
/// The list of articles beside the open one. Everything shown comes from <c>core.View</c>, and
/// every action is an event sent to the core.
/// </summary>
public sealed partial class MainWindow : Window, IReaderEffects
{
    /// <summary>The address used when none is stored. <c>READER_SERVER</c> overrides it.</summary>
    private static readonly string Server =
        Environment.GetEnvironmentVariable("READER_SERVER") ?? "http://127.0.0.1:8737";

    private readonly ReaderCore _core;
    // set while the controls are written from the view, so that they send nothing back
    private bool _drawing;
    private TaskCompletionSource<bool>? _sharing;

    public MainWindow()
    {
        InitializeComponent();
        Title = "Feed Reader";
        var storage = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "feed_reader");
        Directory.CreateDirectory(storage);
        _core = new ReaderCore(this, new ShellcoreConfig { StorageDir = storage, Record = true });
        _core.OnError = Notify;
        _core.OnReset = message =>
        {
            Notify($"The core started again after: {message}");
            Launch();
        };
        _core.View.PropertyChanged += (_, _) => Draw();
        // the unread counts are in the rows of a keyed list, which reports its own changes
        _core.View.Feeds.CollectionChanged += (_, _) => Draw();
        Closed += (_, _) => _core.Dispose();
        Draw();
        Launch();
    }

    /// <summary>Tells the core to connect, at the start and after a reset.</summary>
    private void Launch() => _core.Send(new ReaderEvent.Launch(Server));

    private void Notify(string message)
    {
        NoticeBar.Message = message;
        NoticeBar.IsOpen = true;
    }

    private void Draw()
    {
        var view = _core.View;
        _drawing = true;
        var searching = view.Query.Length > 0;
        var rows = searching ? view.Results : view.Articles;
        if (!ReferenceEquals(List.ItemsSource, rows)) List.ItemsSource = rows;
        if (SearchBox.Text != view.Query) SearchBox.Text = view.Query;
        FeedBox.Visibility = searching ? Visibility.Collapsed : Visibility.Visible;
        DrawFeeds(view);
        SearchStatus.Text = view.SearchError ?? (view.Searching ? "Searching…" : "");
        SearchStatus.Visibility = SearchStatus.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        LiveText.Text = view.Live ? "Live" : "Not live";
        FailItem.IsChecked = view.SimulateErrors;
        if (ServerBox.FocusState == FocusState.Unfocused) ServerBox.Text = view.Server;

        var article = view.Article;
        Detail.Visibility = article is null ? Visibility.Collapsed : Visibility.Visible;
        if (article is not null)
        {
            DetailTitle.Text = article.Title;
            DetailFeed.Text = article.Feed;
            DetailBody.Text = article.Body;
            StarButton.Content = article.Starred ? "Starred" : "Star";
            DetailBusy.IsActive = article.Loading && article.Body.Length == 0;
            DetailError.Message = article.Error ?? "";
            DetailError.IsOpen = article.Error is not null;
            DetailDigest.Text = article.Digest is { } digest ? $"{digest.Words} words. {digest.Excerpt}" : "";
            DetailShared.Visibility = article.Shared ? Visibility.Visible : Visibility.Collapsed;
        }

        UndoBar.Message = view.Undo is { } title ? $"Deleted “{title}”" : "";
        UndoBar.IsOpen = view.Undo is not null;
        ErrorBar.Message = view.Error ?? "";
        ErrorBar.IsOpen = view.Error is not null;
        _drawing = false;
    }

    private void DrawFeeds(ReaderViewModel view)
    {
        if (FeedBox.Items.Count != view.Feeds.Count + 1)
        {
            FeedBox.Items.Clear();
            for (var i = 0; i <= view.Feeds.Count; i++) FeedBox.Items.Add(new ComboBoxItem());
        }
        ((ComboBoxItem)FeedBox.Items[0]).Content = "All feeds";
        var selected = 0;
        for (var i = 0; i < view.Feeds.Count; i++)
        {
            var feed = view.Feeds[i];
            var item = (ComboBoxItem)FeedBox.Items[i + 1];
            item.Content = feed.Unread == 0 ? feed.Title : $"{feed.Title} ({feed.Unread})";
            item.Tag = feed.Id;
            if (view.Selected == feed.Id) selected = i + 1;
        }
        FeedBox.SelectedIndex = selected;
    }

    private void OnRefresh(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.Feeds(new FeedsEvent.Refresh()));

    private void OnConnect(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.Settings(new SettingsEvent.Server(ServerBox.Text)));

    private void OnToggleFail(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.Settings(new SettingsEvent.SimulateErrors(FailItem.IsChecked)));

    private void OnExport(object sender, RoutedEventArgs e) => Export(_core.Recording(), "reader.recording");

    private void OnExportCrash(object sender, RoutedEventArgs e) =>
        Export(_core.CrashRecording(), "reader-crash.recording");

    private void OnCrash(object sender, RoutedEventArgs e) => _core.Send(new ReaderEvent.Crash());

    private void OnQuery(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args)
    {
        if (!_drawing && sender.Text != _core.View.Query)
            _core.Send(new ReaderEvent.Search(new SearchEvent.Query(sender.Text)));
    }

    private void OnFeed(object sender, SelectionChangedEventArgs e)
    {
        if (_drawing || FeedBox.SelectedItem is not ComboBoxItem item) return;
        _core.Send(new ReaderEvent.Feeds(new FeedsEvent.Select(item.Tag as uint?)));
    }

    private void OnOpen(object sender, ItemClickEventArgs e)
    {
        var row = (SharedArticleRow)e.ClickedItem;
        _core.Send(new ReaderEvent.Article(new ArticleEvent.Open(row.Id)));
    }

    private void OnReopen(object sender, RoutedEventArgs e)
    {
        if (_core.View.Article is { } article)
            _core.Send(new ReaderEvent.Article(new ArticleEvent.Open(article.Id)));
    }

    private void OnStar(object sender, RoutedEventArgs e)
    {
        if (_core.View.Article is { } article) _core.Send(new ReaderEvent.ToggleStar(article.Id));
    }

    private void OnStarRow(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.ToggleStar((uint)((Button)sender).Tag));

    private void OnDelete(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.Feeds(new FeedsEvent.Delete((uint)((Button)sender).Tag)));

    private void OnUndo(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.Feeds(new FeedsEvent.Undo()));

    private void OnSummarize(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.Article(new ArticleEvent.Summarize()));

    private void OnShare(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.Article(new ArticleEvent.Share()));

    private void OnClose(object sender, RoutedEventArgs e) =>
        _core.Send(new ReaderEvent.Article(new ArticleEvent.Close()));

    /// <summary>Writes a recording to a file that <c>replay</c> of <c>shellcore::testing</c> reads.</summary>
    private void Export(byte[] recording, string name)
    {
        if (recording.Length == 0)
        {
            Notify("There is no recording.");
            return;
        }
        var file = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), name);
        File.WriteAllBytes(file, recording);
        Notify($"Saved {file}");
    }

    /// <summary>The effect that the app performs itself: the share sheet of Windows.</summary>
    Task<bool> IReaderEffects.Share(SharedShare request, CancellationToken token)
    {
        // Windows does not report every dismissed sheet, so a new share ends the one before it
        _sharing?.TrySetResult(false);
        var done = _sharing = new TaskCompletionSource<bool>();
        token.Register(() => done.TrySetCanceled(token));
        var window = WinRT.Interop.WindowNative.GetWindowHandle(this);
        var manager = DataTransferManagerInterop.GetForWindow(window);
        void Requested(DataTransferManager sender, DataRequestedEventArgs args)
        {
            sender.DataRequested -= Requested;
            var data = args.Request.Data;
            data.Properties.Title = request.Title;
            data.SetWebLink(new Uri(request.Link));
            data.ShareCompleted += (_, _) => done.TrySetResult(true);
            data.ShareCanceled += (_, _) => done.TrySetResult(false);
        }
        manager.DataRequested += Requested;
        DataTransferManagerInterop.ShowShareUIForWindow(window);
        return done.Task;
    }
}
