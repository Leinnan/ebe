    internal static class __APP__Native
    {
        private const string Lib = "__LIBRARY__";

        [DllImport(Lib)] internal static extern IntPtr shellcore_new(byte[] config, UIntPtr length, ShellcoreWakeDelegate wake, IntPtr context);
        [DllImport(Lib)] internal static extern int shellcore_start(IntPtr core, out ShellcoreBuffer requests);
        [DllImport(Lib)] internal static extern int shellcore_update(IntPtr core, byte[] data, UIntPtr length, out ShellcoreBuffer requests);
        [DllImport(Lib)] internal static extern int shellcore_resolve(IntPtr core, ulong id, byte[] data, UIntPtr length, out ShellcoreBuffer requests);
        [DllImport(Lib)] internal static extern int shellcore_cancel(IntPtr core, ulong id);
        [DllImport(Lib)] internal static extern int shellcore_poll(IntPtr core, out ShellcoreBuffer requests);
        [DllImport(Lib)] internal static extern int shellcore_view(IntPtr core, out ShellcoreBuffer view);
        [DllImport(Lib)] internal static extern int shellcore_view_delta(IntPtr core, out ShellcoreBuffer delta);
        [DllImport(Lib)] internal static extern int shellcore_recording(IntPtr core, out ShellcoreBuffer recording);
        [DllImport(Lib)] internal static extern int shellcore_crash_recording(IntPtr core, out ShellcoreBuffer recording);
        [DllImport(Lib)] internal static extern ShellcoreBuffer shellcore_error(IntPtr core);
        [DllImport(Lib)] internal static extern void shellcore_buffer_free(ShellcoreBuffer buffer);
        [DllImport(Lib)] internal static extern void shellcore_free(IntPtr core);

        internal static byte[] Take(ShellcoreBuffer buffer)
        {
            try
            {
                if (buffer.Ptr == IntPtr.Zero || buffer.Len == UIntPtr.Zero) return Array.Empty<byte>();
                var data = new byte[(int)buffer.Len];
                Marshal.Copy(buffer.Ptr, data, 0, data.Length);
                return data;
            }
            finally
            {
                shellcore_buffer_free(buffer);
            }
        }
    }

    /// <summary>
    /// Runs the core: sends it events, performs its effects and keeps <see cref="View"/> current.
    /// Create it on the UI thread: answers come back through its synchronization context.
    /// </summary>
    public sealed class __APP__Core : IDisposable
    {
        public __APP__ViewModel View { get; }

        /// <summary>Called with the message of a call that failed.</summary>
        public Action<string>? OnError { get; set; }

        /// <summary>Called after the core panicked and started again.</summary>
        public Action<string>? OnReset { get; set; }

        private IntPtr _handle;
        private bool _recovering;
        private readonly object _gate = new();
        private readonly System.Threading.SynchronizationContext? _context;
        private readonly ShellcoreWakeDelegate _wake;
        // the open requests, each with the source that stops its work
        private readonly Dictionary<ulong, System.Threading.CancellationTokenSource> _running = new();
//#if SHELL
        private readonly I__APP__Effects _effects;
//#end SHELL
//#if NETWORK
        private readonly System.Net.Http.HttpClient _http;
//#end NETWORK

        public __APP__Core(__PARAMETERS__)
        {
            var settings = config ?? new ShellcoreConfig();
            settings.Schema = __APP__Schema.Hash;
            var bytes = settings.Encode();
            _context = System.Threading.SynchronizationContext.Current;
//#if SHELL
            _effects = effects;
//#end SHELL
//#if NETWORK
            _http = http ?? new System.Net.Http.HttpClient();
//#end NETWORK
            _wake = _ => Post(Poll);
            _handle = __APP__Native.shellcore_new(bytes, (UIntPtr)bytes.Length, _wake, IntPtr.Zero);
            if (_handle == IntPtr.Zero)
                throw new ShellcoreException(ShellcoreStatus.Error, TakeError(IntPtr.Zero));
            __APP__Native.shellcore_view(_handle, out var view);
            View = new __APP__ViewModel(__VIEW__.FromMsgPack(__APP__Native.Take(view)));
            lock (_gate)
            {
                var status = __APP__Native.shellcore_start(_handle, out var requests);
                Finish(status, __APP__Native.Take(requests));
                Refresh();
            }
        }

        public void Send(__EVENT__ value)
        {
            var bytes = value.ToMsgPack();
            lock (_gate)
            {
                if (_handle == IntPtr.Zero) return;
                var status = __APP__Native.shellcore_update(_handle, bytes, (UIntPtr)bytes.Length, out var requests);
                Finish(status, __APP__Native.Take(requests));
            }
        }

        /// <summary>Takes the answers of the core's own handlers. The core asks for it when they are ready.</summary>
        public void Poll()
        {
            lock (_gate)
            {
                if (_handle == IntPtr.Zero) return;
                var status = __APP__Native.shellcore_poll(_handle, out var requests);
                Finish(status, __APP__Native.Take(requests));
            }
        }

        /// <summary>The recorded session, when <see cref="ShellcoreConfig.Record"/> is set.</summary>
        public byte[] Recording()
        {
            __APP__Native.shellcore_recording(_handle, out var recording);
            return __APP__Native.Take(recording);
        }

        /// <summary>The recording that ended in the last panic.</summary>
        public byte[] CrashRecording()
        {
            __APP__Native.shellcore_crash_recording(_handle, out var recording);
            return __APP__Native.Take(recording);
        }

        public string LastError() => TakeError(_handle);

        public void Dispose()
        {
            IntPtr handle;
            lock (_gate)
            {
                handle = _handle;
                _handle = IntPtr.Zero;
                StopAll();
            }
            // outside the lock: freeing waits for the core's threads, which may be posting a wake
            if (handle != IntPtr.Zero) __APP__Native.shellcore_free(handle);
        }

        private static string TakeError(IntPtr core) =>
            Encoding.UTF8.GetString(__APP__Native.Take(__APP__Native.shellcore_error(core)));

        private void Post(Action work)
        {
            if (_context is null) System.Threading.ThreadPool.QueueUserWorkItem(_ => work());
            else _context.Post(_ => work(), null);
        }

        private void Resolve(ulong id, byte[] bytes)
        {
            var status = __APP__Native.shellcore_resolve(_handle, id, bytes, (UIntPtr)bytes.Length, out var requests);
            Finish(status, __APP__Native.Take(requests));
        }

        private void StopAll()
        {
            foreach (var source in _running.Values) source.Cancel();
            _running.Clear();
        }

        // reports the status of a call and performs the requests it returned
        private void Finish(int status, byte[] requests)
        {
            var reset = status == (int)ShellcoreStatus.Reset;
            if (reset)
            {
                StopAll();
                OnReset?.Invoke(LastError());
            }
            else if (status != 0)
            {
                OnError?.Invoke(LastError());
            }
            var render = reset;
            if (requests.Length > 0)
            {
                var r = new MsgPackReader(requests);
                var count = r.ReadArrayHeader();
                for (var i = 0; i < count; i++)
                {
                    var (request, _) = r.ReadVariantHeader();
                    r.ReadArrayHeader();
                    var id = r.ReadUInt();
                    if (request == "Cancel")
                    {
                        if (_running.Remove(id, out var source)) source.Cancel();
                        continue;
                    }
                    switch (__EFFECT__.Decode(r))
                    {
__CASES__
                    }
                }
            }
            if (render) Refresh();
        }

        private void Refresh()
        {
            var status = __APP__Native.shellcore_view_delta(_handle, out var delta);
            var bytes = __APP__Native.Take(delta);
            if (status == 0)
            {
                View.Apply(bytes);
            }
            else if (!_recovering)
            {
                // a panic in `view` starts the core again; do not loop if it panics again
                _recovering = true;
                Finish(status, bytes);
                _recovering = false;
            }
        }

        private System.Threading.CancellationToken Open(ulong id)
        {
            var source = new System.Threading.CancellationTokenSource();
            _running[id] = source;
            return source.Token;
        }

        // runs `work` and answers the request `id`, unless it is canceled first
        private async void Answer(ulong id, Func<System.Threading.CancellationToken, System.Threading.Tasks.Task<byte[]>> work)
        {
            var token = Open(id);
            try
            {
                var bytes = await work(token).ConfigureAwait(false);
                Post(() =>
                {
                    lock (_gate)
                    {
                        if (_handle != IntPtr.Zero && _running.Remove(id)) Resolve(id, bytes);
                    }
                });
            }
            catch (Exception error)
            {
                Post(() => OnError?.Invoke(error.ToString()));
            }
        }

        // waits for the app's streaming effect to end
        private async void Watch(ulong id, System.Threading.Tasks.Task work)
        {
            try
            {
                await work.ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
            }
            catch (Exception error)
            {
                Post(() => OnError?.Invoke(error.ToString()));
            }
            End(id);
        }

        // tells the core that the streaming request `id` gets no more answers, from any thread
        private void End(ulong id)
        {
            Post(() =>
            {
                lock (_gate)
                {
                    if (_handle != IntPtr.Zero && _running.Remove(id)) __APP__Native.shellcore_cancel(_handle, id);
                }
            });
        }

        // one of the answers to the streaming request `id`, from any thread
        private void Reply(ulong id, byte[] bytes)
        {
            Post(() =>
            {
                lock (_gate)
                {
                    if (_handle != IntPtr.Zero && _running.ContainsKey(id)) Resolve(id, bytes);
                }
            });
        }
//#if HTTP

        private async System.Threading.Tasks.Task<byte[]> Perform(__HTTP_REQUEST__ request, System.Threading.CancellationToken token)
        {
            return (await Request(request, token).ConfigureAwait(false)).ToMsgPack();
        }

        private async System.Threading.Tasks.Task<__HTTP_RESULT__> Request(__HTTP_REQUEST__ request, System.Threading.CancellationToken token)
        {
            if (!Uri.TryCreate(request.Url, UriKind.Absolute, out var url))
                return new __HTTP_RESULT__.Err(new __HTTP_ERROR__.InvalidUrl(request.Url));
            try
            {
                var method = new System.Net.Http.HttpMethod(request.Method.ToString().ToUpperInvariant());
                using var native = new System.Net.Http.HttpRequestMessage(method, url);
                if (request.Body.Length > 0) native.Content = new System.Net.Http.ByteArrayContent(request.Body);
                foreach (var header in request.Headers)
                {
                    if (!native.Headers.TryAddWithoutValidation(header.Name, header.Value))
                        native.Content?.Headers.TryAddWithoutValidation(header.Name, header.Value);
                }
                using var response = await _http.SendAsync(native, token).ConfigureAwait(false);
                var headers = new System.Collections.Generic.List<__HTTP_HEADER__>();
                foreach (var header in response.Headers)
                    foreach (var value in header.Value) headers.Add(new __HTTP_HEADER__(header.Key, value));
                foreach (var header in response.Content.Headers)
                    foreach (var value in header.Value) headers.Add(new __HTTP_HEADER__(header.Key, value));
                var body = await response.Content.ReadAsByteArrayAsync(token).ConfigureAwait(false);
                return new __HTTP_RESULT__.Ok(new __HTTP_RESPONSE__((ushort)response.StatusCode, headers, body));
            }
            catch (OperationCanceledException)
            {
                return new __HTTP_RESULT__.Err(new __HTTP_ERROR__.Timeout("timed out"));
            }
            catch (Exception error)
            {
                return new __HTTP_RESULT__.Err(new __HTTP_ERROR__.Network(error.Message));
            }
        }
//#end HTTP
//#if SSE

        private async void Stream(ulong id, __SSE_REQUEST__ request)
        {
            var token = Open(id);
            void Report(__SSE_EVENT__ value)
            {
                if (!token.IsCancellationRequested) Reply(id, value.ToMsgPack());
            }
            try
            {
                using var native = new System.Net.Http.HttpRequestMessage(System.Net.Http.HttpMethod.Get, request.Url);
                native.Headers.TryAddWithoutValidation("Accept", "text/event-stream");
                foreach (var header in request.Headers) native.Headers.TryAddWithoutValidation(header.Name, header.Value);
                using var response = await _http.SendAsync(native, System.Net.Http.HttpCompletionOption.ResponseHeadersRead, token).ConfigureAwait(false);
                if (!response.IsSuccessStatusCode)
                {
                    Report(new __SSE_EVENT__.Error("the server refused the stream"));
                }
                else
                {
                    Report(new __SSE_EVENT__.Open());
                    var parser = new ShellcoreSseParser();
                    using var body = await response.Content.ReadAsStreamAsync(token).ConfigureAwait(false);
                    using var reader = new System.IO.StreamReader(body);
                    while (await reader.ReadLineAsync(token).ConfigureAwait(false) is { } line)
                    {
                        if (parser.Push(line) is { } message)
                            Report(new __SSE_EVENT__.Message(message.Event, message.Data, message.Id));
                    }
                    Report(new __SSE_EVENT__.Closed());
                }
            }
            catch (Exception error)
            {
                Report(new __SSE_EVENT__.Error(error.Message));
            }
            End(id);
        }
//#end SSE
    }
}
