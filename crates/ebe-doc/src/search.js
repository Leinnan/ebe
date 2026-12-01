// Search over the items listed in search-index.js. Each entry is
// { n: name, q: name with its type or package, k: kind, u: page, d: summary }.
(function () {
    "use strict";
    var input = document.getElementById("search");
    var results = document.getElementById("results");
    var content = document.getElementById("content");
    var index = window.SEARCH_INDEX || [];
    var root = document.body.getAttribute("data-root") || "";
    var LIMIT = 60;

    // How well an entry answers a query: lower is better, -1 is not at all.
    function rank(entry, query) {
        var name = entry.n.toLowerCase();
        if (name === query) return 0;
        if (name.indexOf(query) === 0) return 1;
        if (name.indexOf(query) > 0) return 2;
        if (entry.q.toLowerCase().indexOf(query) >= 0) return 3;
        return -1;
    }

    function show(query) {
        results.textContent = "";
        if (!query) {
            results.hidden = true;
            content.hidden = false;
            return;
        }
        var found = [];
        for (var i = 0; i < index.length; i++) {
            var r = rank(index[i], query);
            if (r >= 0) found.push({ rank: r, entry: index[i] });
        }
        found.sort(function (a, b) {
            return a.rank - b.rank || a.entry.q.length - b.entry.q.length || (a.entry.q < b.entry.q ? -1 : 1);
        });
        var title = document.createElement("h1");
        title.textContent = found.length === 0 ? "Nothing found" : "Search results";
        results.appendChild(title);
        found.slice(0, LIMIT).forEach(function (hit) {
            var link = document.createElement("a");
            link.href = root + hit.entry.u;
            var parts = [["kind", hit.entry.k], ["name", hit.entry.q], ["summary", hit.entry.d]];
            parts.forEach(function (part) {
                var span = document.createElement("span");
                span.className = part[0];
                span.textContent = part[1];
                link.appendChild(span);
            });
            results.appendChild(link);
        });
        results.hidden = false;
        content.hidden = true;
    }

    input.addEventListener("input", function () {
        show(input.value.trim().toLowerCase());
    });
    document.addEventListener("keydown", function (event) {
        if (event.key === "/" && document.activeElement !== input) {
            event.preventDefault();
            input.focus();
        } else if (event.key === "Escape" && document.activeElement === input) {
            input.value = "";
            show("");
            input.blur();
        }
    });
})();
