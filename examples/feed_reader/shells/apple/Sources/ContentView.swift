import SwiftUI

/// The list of articles beside the open one. Everything shown comes from `core.view`, and every
/// action is an event sent to the core.
struct ContentView: View {
    let reader: Reader
    @State private var address = ""
    @State private var editingAddress = false

    private var core: ReaderCore { reader.core }
    private var view: ReaderViewModel { reader.core.view }

    private var openArticle: Binding<UInt32?> {
        Binding(
            get: { view.article?.id },
            set: { id in
                if let id {
                    if id != view.article?.id { core.send(.article(.open(id))) }
                } else {
                    core.send(.article(.close))
                }
            })
    }

    private var query: Binding<String> {
        Binding(get: { view.query }, set: { core.send(.search(.query($0))) })
    }

    private var selectedFeed: Binding<UInt32?> {
        Binding(get: { view.selected }, set: { core.send(.feeds(.select($0))) })
    }

    var body: some View {
        NavigationSplitView {
            list
                .navigationTitle("Feed Reader")
                .searchable(text: query, prompt: "Search")
                .toolbar { toolbar }
                .navigationSplitViewColumnWidth(min: 280, ideal: 340)
        } detail: {
            detail
        }
        .alert("Server address", isPresented: $editingAddress) {
            TextField("http://127.0.0.1:8737", text: $address)
            Button("Connect") { core.send(.settings(.server(address))) }
            Button("Cancel", role: .cancel) {}
        }
    }

    private var list: some View {
        List(selection: openArticle) {
            if view.query.isEmpty {
                Picker("Feed", selection: selectedFeed) {
                    Text("All feeds").tag(UInt32?.none)
                    ForEach(view.feeds) { feed in
                        Text(feed.unread == 0 ? feed.title : "\(feed.title) (\(feed.unread))")
                            .tag(UInt32?.some(feed.id))
                    }
                }
                ForEach(view.articles) { row in article(row) }
            } else {
                if view.searching { ProgressView() }
                if let error = view.searchError { Text(error).foregroundStyle(.red) }
                ForEach(view.results) { row in article(row) }
            }
        }
        .refreshable {
            core.send(.feeds(.refresh))
            while view.loading { try? await Task.sleep(for: .milliseconds(100)) }
        }
        .safeAreaInset(edge: .bottom) { banners }
    }

    private func article(_ row: SharedArticleRow) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(row.title).fontWeight(row.read ? .regular : .semibold)
                if row.starred { Image(systemName: "star.fill").foregroundStyle(.yellow) }
            }
            Text(row.preview).font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
            Text("\(row.feed) · \(date(row.published))").font(.caption).foregroundStyle(.secondary)
        }
        .tag(row.id)
        .swipeActions(edge: .trailing) {
            Button("Delete", role: .destructive) { core.send(.feeds(.delete(row.id))) }
        }
        .swipeActions(edge: .leading) {
            Button(row.starred ? "Unstar" : "Star") { core.send(.toggleStar(row.id)) }.tint(.yellow)
        }
        .contextMenu {
            Button(row.starred ? "Unstar" : "Star") { core.send(.toggleStar(row.id)) }
            Button("Delete", role: .destructive) { core.send(.feeds(.delete(row.id))) }
        }
    }

    private func date(_ seconds: UInt64) -> String {
        Date(timeIntervalSince1970: TimeInterval(seconds)).formatted(date: .abbreviated, time: .shortened)
    }

    @ViewBuilder
    private var banners: some View {
        VStack(spacing: 8) {
            if let title = view.undo {
                banner("Deleted “\(title)”", action: "Undo") { core.send(.feeds(.undo)) }
            }
            if let error = view.error {
                banner(error, action: "Retry") { core.send(.feeds(.refresh)) }
            }
            if let notice = reader.notice {
                banner(notice, action: "Close") { reader.notice = nil }
            }
        }
        .padding(8)
    }

    private func banner(_ text: String, action: String, perform: @escaping () -> Void) -> some View {
        HStack {
            Text(text).font(.callout).lineLimit(3)
            Spacer()
            Button(action, action: perform)
        }
        .padding(10)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
    }

    @ViewBuilder
    private var detail: some View {
        if let article = view.article {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text(article.title).font(.title.bold())
                    Text(article.feed).foregroundStyle(.secondary)
                    if article.loading && article.body.isEmpty { ProgressView() }
                    if let error = article.error {
                        banner(error, action: "Retry") { core.send(.article(.open(article.id))) }
                    }
                    Text(article.body)
                    if let digest = article.digest {
                        Text("\(digest.words) words. \(digest.excerpt)").font(.callout).italic()
                    }
                    if article.shared { Label("Shared", systemImage: "checkmark") }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding()
            }
            .toolbar {
                Button("Star", systemImage: article.starred ? "star.fill" : "star") {
                    core.send(.toggleStar(article.id))
                }
                Button("Summarize", systemImage: "text.badge.star") { core.send(.article(.summarize)) }
                Button("Share", systemImage: "square.and.arrow.up") { core.send(.article(.share)) }
            }
        } else {
            ContentUnavailableView("No article", systemImage: "doc.text",
                                   description: Text("Choose one from the list."))
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItem {
            Button("Refresh", systemImage: "arrow.clockwise") { core.send(.feeds(.refresh)) }
        }
        ToolbarItem {
            Menu("Debug", systemImage: "ladybug") {
                Text(view.live ? "Live: connected" : "Live: not connected")
                Toggle("Make requests fail", isOn: Binding(
                    get: { view.simulateErrors },
                    set: { core.send(.settings(.simulateErrors($0))) }))
                Button("Server address…") {
                    address = view.server
                    editingAddress = true
                }
                Button("Export recording") { reader.export(core.recording(), as: "reader.recording") }
                Button("Crash the core") { core.send(.crash) }
                Button("Export crash recording") {
                    reader.export(core.crashRecording(), as: "reader-crash.recording")
                }
            }
        }
    }
}
