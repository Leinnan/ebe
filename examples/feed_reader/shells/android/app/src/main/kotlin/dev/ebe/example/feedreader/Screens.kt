@file:OptIn(ExperimentalMaterial3Api::class)

package dev.ebe.example.feedreader

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxDefaults
import androidx.compose.material3.SwipeToDismissBoxState
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.ebe.shellcore.ArticleEvent
import dev.ebe.shellcore.FeedsEvent
import dev.ebe.shellcore.ReaderDetail
import dev.ebe.shellcore.ReaderEvent
import dev.ebe.shellcore.SearchEvent
import dev.ebe.shellcore.SettingsEvent
import dev.ebe.shellcore.SharedArticleRow
import java.text.DateFormat
import java.util.Date

/**
 * The list of articles, or the open one. Everything shown comes from `core.view`, and every
 * action is an event sent to the core.
 */
@Composable
fun ReaderScreen(reader: Reader) {
    val core = reader.core
    val article = core.view.article
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(if (article == null) "Feed Reader" else article.feed) },
                navigationIcon = {
                    if (article != null) {
                        TextButton(onClick = { core.send(ReaderEvent.Article(ArticleEvent.Close)) }) { Text("Back") }
                    }
                },
                actions = {
                    if (article == null) {
                        TextButton(onClick = { core.send(ReaderEvent.Feeds(FeedsEvent.Refresh)) }) { Text("Refresh") }
                        DebugMenu(reader)
                    }
                },
            )
        },
        bottomBar = { Banners(reader) },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            if (article == null) {
                Articles(reader)
            } else {
                BackHandler { core.send(ReaderEvent.Article(ArticleEvent.Close)) }
                Detail(reader, article)
            }
        }
    }
}

@Composable
private fun Articles(reader: Reader) {
    val core = reader.core
    val view = core.view
    OutlinedTextField(
        value = view.query,
        onValueChange = { core.send(ReaderEvent.Search(SearchEvent.Query(it))) },
        label = { Text("Search") },
        singleLine = true,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    )
    if (view.query.isEmpty()) {
        Row(
            Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            FilterChip(
                selected = view.selected == null,
                onClick = { core.send(ReaderEvent.Feeds(FeedsEvent.Select(null))) },
                label = { Text("All") },
            )
            for (feed in view.feeds) {
                FilterChip(
                    selected = view.selected == feed.id,
                    onClick = { core.send(ReaderEvent.Feeds(FeedsEvent.Select(feed.id))) },
                    label = { Text(if (feed.unread == 0u) feed.title else "${feed.title} (${feed.unread})") },
                )
            }
        }
        PullToRefreshBox(
            isRefreshing = view.loading,
            onRefresh = { core.send(ReaderEvent.Feeds(FeedsEvent.Refresh)) },
            modifier = Modifier.fillMaxSize(),
        ) {
            val list = rememberLazyListState()
            // a lazy list keeps its first row in place, so follow new articles while at the top
            LaunchedEffect(view.articles.firstOrNull()?.id) {
                if (list.firstVisibleItemIndex <= 1) list.scrollToItem(0)
            }
            LazyColumn(Modifier.fillMaxSize(), state = list) {
                items(view.articles, key = { it.id.toLong() }) { row -> ArticleItem(reader, row) }
            }
        }
    } else {
        if (view.searching) CircularProgressIndicator(Modifier.padding(16.dp))
        view.searchError?.let { Text(it, Modifier.padding(16.dp), MaterialTheme.colorScheme.error) }
        LazyColumn(Modifier.fillMaxSize()) {
            items(view.results, key = { it.id.toLong() }) { row -> ArticleItem(reader, row) }
        }
    }
}

@Composable
private fun ArticleItem(reader: Reader, row: SharedArticleRow) {
    val core = reader.core
    // not the saveable state of `rememberSwipeToDismissBoxState`: it is kept for the row's key, and
    // "Undo" would bring the row back still swiped, which deletes it again
    val threshold = SwipeToDismissBoxDefaults.positionalThreshold
    val swipe = remember { SwipeToDismissBoxState(SwipeToDismissBoxValue.Settled, threshold) }
    LaunchedEffect(swipe.currentValue) {
        if (swipe.currentValue == SwipeToDismissBoxValue.EndToStart) {
            core.send(ReaderEvent.Feeds(FeedsEvent.Delete(row.id)))
        }
    }
    SwipeToDismissBox(
        state = swipe,
        enableDismissFromStartToEnd = false,
        backgroundContent = {
            Row(Modifier.fillMaxSize().padding(16.dp), Arrangement.End, Alignment.CenterVertically) {
                Text("Delete", color = MaterialTheme.colorScheme.error)
            }
        },
    ) {
        Surface {
            Column(Modifier.clickable { core.send(ReaderEvent.Article(ArticleEvent.Open(row.id))) }) {
                Row(Modifier.padding(start = 16.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(row.title, fontWeight = if (row.read) FontWeight.Normal else FontWeight.SemiBold)
                        Text(row.preview, style = MaterialTheme.typography.bodySmall, maxLines = 2)
                        Text("${row.feed} · ${date(row.published)}", style = MaterialTheme.typography.labelSmall)
                    }
                    TextButton(onClick = { core.send(ReaderEvent.ToggleStar(row.id)) }) {
                        Text(if (row.starred) "★" else "☆")
                    }
                }
                HorizontalDivider()
            }
        }
    }
}

private fun date(seconds: Long): String =
    DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(seconds * 1000))

@Composable
private fun Detail(reader: Reader, article: ReaderDetail) {
    val core = reader.core
    Column(
        Modifier.verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(article.title, style = MaterialTheme.typography.headlineSmall)
        Row {
            TextButton(onClick = { core.send(ReaderEvent.ToggleStar(article.id)) }) {
                Text(if (article.starred) "★ Starred" else "☆ Star")
            }
            TextButton(onClick = { core.send(ReaderEvent.Article(ArticleEvent.Summarize)) }) { Text("Summarize") }
            TextButton(onClick = { core.send(ReaderEvent.Article(ArticleEvent.Share)) }) { Text("Share") }
        }
        if (article.loading && article.body.isEmpty()) CircularProgressIndicator()
        article.error?.let { message ->
            Banner(message, "Retry") { core.send(ReaderEvent.Article(ArticleEvent.Open(article.id))) }
        }
        Text(article.body)
        article.digest?.let { Text("${it.words} words. ${it.excerpt}", style = MaterialTheme.typography.bodySmall) }
        if (article.shared) Text("Shared", style = MaterialTheme.typography.labelMedium)
    }
}

@Composable
private fun Banners(reader: Reader) {
    val core = reader.core
    val view = core.view
    Column(Modifier.navigationBarsPadding().padding(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        view.undo?.let { title ->
            Banner("Deleted “$title”", "Undo") { core.send(ReaderEvent.Feeds(FeedsEvent.Undo)) }
        }
        view.error?.let { Banner(it, "Retry") { core.send(ReaderEvent.Feeds(FeedsEvent.Refresh)) } }
        reader.notice?.let { Banner(it, "Close") { reader.notice = null } }
    }
}

@Composable
private fun Banner(text: String, action: String, perform: () -> Unit) {
    Surface(tonalElevation = 4.dp, shadowElevation = 2.dp, shape = MaterialTheme.shapes.medium) {
        Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
            TextButton(onClick = perform) { Text(action) }
        }
    }
}

@Composable
private fun DebugMenu(reader: Reader) {
    val core = reader.core
    var open by remember { mutableStateOf(false) }
    var address by remember { mutableStateOf<String?>(null) }
    TextButton(onClick = { open = true }) { Text("Debug") }
    DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
        fun close(action: () -> Unit): () -> Unit = {
            open = false
            action()
        }
        DropdownMenuItem(
            text = { Text(if (core.view.live) "Live: connected" else "Live: not connected") },
            enabled = false,
            onClick = {},
        )
        DropdownMenuItem(
            text = { Text(if (core.view.simulateErrors) "Let requests succeed" else "Make requests fail") },
            onClick = close {
                core.send(ReaderEvent.Settings(SettingsEvent.SimulateErrors(!core.view.simulateErrors)))
            },
        )
        DropdownMenuItem(text = { Text("Server address…") }, onClick = close { address = core.view.server })
        DropdownMenuItem(
            text = { Text("Export recording") },
            onClick = close { reader.export(core.recording(), "reader.recording") },
        )
        DropdownMenuItem(text = { Text("Crash the core") }, onClick = close { core.send(ReaderEvent.Crash) })
        DropdownMenuItem(
            text = { Text("Export crash recording") },
            onClick = close { reader.export(core.crashRecording(), "reader-crash.recording") },
        )
    }
    address?.let { text ->
        AlertDialog(
            onDismissRequest = { address = null },
            title = { Text("Server address") },
            text = { OutlinedTextField(value = text, onValueChange = { address = it }, singleLine = true) },
            confirmButton = {
                TextButton(onClick = {
                    core.send(ReaderEvent.Settings(SettingsEvent.Server(text)))
                    address = null
                }) { Text("Connect") }
            },
        )
    }
}
