using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace Shellcore.Runtime
{
    public enum ShellcoreStatus
    {
        Ok = 0,
        Error = 1,
        Reset = 2,
    }

    public sealed class ShellcoreException : Exception
    {
        public ShellcoreStatus Status { get; }
        public ShellcoreException(ShellcoreStatus status, string message) : base(message)
        {
            Status = status;
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct ShellcoreBuffer
    {
        public IntPtr Ptr;
        public UIntPtr Len;
    }

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate void ShellcoreWakeDelegate(IntPtr ctx);

    public sealed class MsgPackWriter
    {
        private readonly MemoryStream _out = new();

        public byte[] ToArray() => _out.ToArray();

        public void WriteNil() => _out.WriteByte(0xc0);
        public void WriteBool(bool value) => _out.WriteByte((byte)(value ? 0xc3 : 0xc2));

        public void WriteUInt(ulong value)
        {
            if (value < 128) _out.WriteByte((byte)value);
            else if (value < 256) { _out.WriteByte(0xcc); _out.WriteByte((byte)value); }
            else if (value < 65536) { _out.WriteByte(0xcd); PushBE(value, 2); }
            else if (value < 4_294_967_296UL) { _out.WriteByte(0xce); PushBE(value, 4); }
            else { _out.WriteByte(0xcf); PushBE(value, 8); }
        }

        public void WriteInt(long value)
        {
            if (value >= 0) WriteUInt((ulong)value);
            else if (value >= -32) _out.WriteByte(unchecked((byte)value));
            else if (value >= -128) { _out.WriteByte(0xd0); _out.WriteByte(unchecked((byte)value)); }
            else if (value >= -32768) { _out.WriteByte(0xd1); PushBE(unchecked((ulong)value), 2); }
            else if (value >= -2_147_483_648L) { _out.WriteByte(0xd2); PushBE(unchecked((ulong)value), 4); }
            else { _out.WriteByte(0xd3); PushBE(unchecked((ulong)value), 8); }
        }

        public void WriteFloat(float value)
        {
            _out.WriteByte(0xca);
            PushBE((uint)BitConverter.SingleToInt32Bits(value), 4);
        }

        public void WriteDouble(double value)
        {
            _out.WriteByte(0xcb);
            PushBE(unchecked((ulong)BitConverter.DoubleToInt64Bits(value)), 8);
        }

        public void WriteString(string value)
        {
            var data = Encoding.UTF8.GetBytes(value);
            var n = data.Length;
            if (n < 32) _out.WriteByte((byte)(0xa0 | n));
            else if (n < 256) { _out.WriteByte(0xd9); _out.WriteByte((byte)n); }
            else if (n < 65536) { _out.WriteByte(0xda); PushBE((ulong)n, 2); }
            else { _out.WriteByte(0xdb); PushBE((ulong)n, 4); }
            _out.Write(data, 0, data.Length);
        }

        public void WriteChar(char value) => WriteString(value.ToString());

        public void WriteBytes(byte[] data)
        {
            var n = data.Length;
            if (n < 256) { _out.WriteByte(0xc4); _out.WriteByte((byte)n); }
            else if (n < 65536) { _out.WriteByte(0xc5); PushBE((ulong)n, 2); }
            else { _out.WriteByte(0xc6); PushBE((ulong)n, 4); }
            _out.Write(data, 0, data.Length);
        }

        public void WriteArrayHeader(int count)
        {
            if (count < 16) _out.WriteByte((byte)(0x90 | count));
            else if (count < 65536) { _out.WriteByte(0xdc); PushBE((ulong)count, 2); }
            else { _out.WriteByte(0xdd); PushBE((ulong)count, 4); }
        }

        public void WriteMapHeader(int count)
        {
            if (count < 16) _out.WriteByte((byte)(0x80 | count));
            else if (count < 65536) { _out.WriteByte(0xde); PushBE((ulong)count, 2); }
            else { _out.WriteByte(0xdf); PushBE((ulong)count, 4); }
        }

        public void WriteRaw(byte[] raw) => _out.Write(raw, 0, raw.Length);

        public void WriteVariant(string name)
        {
            WriteMapHeader(1);
            WriteString(name);
        }

        public void WriteOptionalRef<T>(T? value, Action<T> item) where T : class
        {
            if (value is null) WriteNil(); else item(value);
        }

        public void WriteOptionalValue<T>(T? value, Action<T> item) where T : struct
        {
            if (value.HasValue) item(value.Value); else WriteNil();
        }

        public void WriteList<T>(IReadOnlyList<T> list, Action<T> item)
        {
            WriteArrayHeader(list.Count);
            foreach (var element in list) item(element);
        }

        public void WriteMap<K, V>(IReadOnlyDictionary<K, V> map, Action<K> key, Action<V> value) where K : notnull
        {
            WriteMapHeader(map.Count);
            foreach (var entry in map)
            {
                key(entry.Key);
                value(entry.Value);
            }
        }

        private void PushBE(ulong value, int count)
        {
            for (int i = count - 1; i >= 0; i--)
                _out.WriteByte((byte)((value >> (i * 8)) & 0xff));
        }
    }

    public sealed class MsgPackReader
    {
        private readonly byte[] _bytes;
        public int Pos { get; private set; }

        public MsgPackReader(byte[] bytes) => _bytes = bytes;
        public bool IsDone => Pos >= _bytes.Length;
        public bool PeekNil() => Pos < _bytes.Length && _bytes[Pos] == 0xc0;

        private byte ReadU8()
        {
            if (Pos >= _bytes.Length) throw new InvalidDataException($"unexpected end of input at byte {Pos}");
            return _bytes[Pos++];
        }

        private ulong ReadBE(int count)
        {
            if (Pos + count > _bytes.Length) throw new InvalidDataException($"unexpected end of input at byte {Pos}");
            ulong v = 0;
            for (int i = 0; i < count; i++) v = (v << 8) | _bytes[Pos++];
            return v;
        }

        private byte[] ReadSlice(int count)
        {
            if (count < 0 || Pos + count > _bytes.Length) throw new InvalidDataException($"unexpected end of input at byte {Pos}");
            var slice = new byte[count];
            Buffer.BlockCopy(_bytes, Pos, slice, 0, count);
            Pos += count;
            return slice;
        }

        public void ReadNil()
        {
            var b = ReadU8();
            if (b == 0xc0 || b == 0x90) return;
            throw new InvalidDataException($"expected nil, got 0x{b:x}");
        }

        public bool ReadBool()
        {
            var b = ReadU8();
            return b switch
            {
                0xc2 => false,
                0xc3 => true,
                _ => throw new InvalidDataException($"expected bool, got 0x{b:x}"),
            };
        }

        public ulong ReadUInt()
        {
            var b = ReadU8();
            if (b < 0x80) return b;
            return b switch
            {
                0xcc => ReadBE(1),
                0xcd => ReadBE(2),
                0xce => ReadBE(4),
                0xcf => ReadBE(8),
                _ => throw new InvalidDataException($"expected uint, got 0x{b:x}"),
            };
        }

        public long ReadInt()
        {
            var b = ReadU8();
            if (b < 0x80) return b;
            if (b >= 0xe0) return unchecked((sbyte)b);
            return b switch
            {
                0xcc => (long)ReadBE(1),
                0xcd => (long)ReadBE(2),
                0xce => (long)ReadBE(4),
                0xcf => checked((long)ReadBE(8)),
                0xd0 => unchecked((sbyte)ReadU8()),
                0xd1 => unchecked((short)ReadBE(2)),
                0xd2 => unchecked((int)ReadBE(4)),
                0xd3 => unchecked((long)ReadBE(8)),
                _ => throw new InvalidDataException($"expected int, got 0x{b:x}"),
            };
        }

        public float ReadFloat()
        {
            var b = ReadU8();
            return b switch
            {
                0xca => BitConverter.Int32BitsToSingle(unchecked((int)ReadBE(4))),
                0xcb => (float)BitConverter.Int64BitsToDouble(unchecked((long)ReadBE(8))),
                _ => BackAndReadInt(() => (float)ReadInt()),
            };
        }

        public double ReadDouble()
        {
            var b = ReadU8();
            return b switch
            {
                0xca => BitConverter.Int32BitsToSingle(unchecked((int)ReadBE(4))),
                0xcb => BitConverter.Int64BitsToDouble(unchecked((long)ReadBE(8))),
                _ => BackAndReadInt(() => (double)ReadInt()),
            };
        }

        private T BackAndReadInt<T>(Func<T> fn) { Pos--; return fn(); }

        public string ReadString()
        {
            var b = ReadU8();
            int len = b switch
            {
                >= 0xa0 and <= 0xbf => b & 0x1f,
                0xd9 or 0xc4 => (int)ReadBE(1),
                0xda or 0xc5 => (int)ReadBE(2),
                0xdb or 0xc6 => (int)ReadBE(4),
                _ => throw new InvalidDataException($"expected str, got 0x{b:x}"),
            };
            return Encoding.UTF8.GetString(ReadSlice(len));
        }

        public char ReadChar()
        {
            var s = ReadString();
            if (s.Length != 1) throw new InvalidDataException($"expected single char, got {s}");
            return s[0];
        }

        public byte[] ReadBytes()
        {
            var b = ReadU8();
            if (b == 0xc4) return ReadSlice((int)ReadBE(1));
            if (b == 0xc5) return ReadSlice((int)ReadBE(2));
            if (b == 0xc6) return ReadSlice((int)ReadBE(4));
            if (b is >= 0x90 and <= 0x9f) return ReadByteArray(b & 0x0f);
            if (b == 0xdc) return ReadByteArray((int)ReadBE(2));
            if (b == 0xdd) return ReadByteArray((int)ReadBE(4));
            throw new InvalidDataException($"expected bin, got 0x{b:x}");
        }

        private byte[] ReadByteArray(int n)
        {
            var outBytes = new byte[n];
            for (int i = 0; i < n; i++) outBytes[i] = (byte)ReadUInt();
            return outBytes;
        }

        public int ReadArrayHeader()
        {
            var b = ReadU8();
            if (b is >= 0x90 and <= 0x9f) return b & 0x0f;
            if (b == 0xdc) return (int)ReadBE(2);
            if (b == 0xdd) return (int)ReadBE(4);
            throw new InvalidDataException($"expected array, got 0x{b:x}");
        }

        public int ReadMapHeader()
        {
            var b = ReadU8();
            if (b is >= 0x80 and <= 0x8f) return b & 0x0f;
            if (b == 0xde) return (int)ReadBE(2);
            if (b == 0xdf) return (int)ReadBE(4);
            throw new InvalidDataException($"expected map, got 0x{b:x}");
        }

        public void ExpectArray(int count)
        {
            var found = ReadArrayHeader();
            if (found != count) throw new InvalidDataException($"expected {count} fields, found {found}");
        }

        public ShellcoreUnit ReadUnit()
        {
            ReadNil();
            return default;
        }

        public T? ReadOptionalRef<T>(Func<T> item) where T : class
        {
            if (!PeekNil()) return item();
            ReadNil();
            return null;
        }

        public T? ReadOptionalValue<T>(Func<T> item) where T : struct
        {
            if (!PeekNil()) return item();
            ReadNil();
            return null;
        }

        public List<T> ReadList<T>(Func<T> item)
        {
            var count = ReadArrayHeader();
            var list = new List<T>(Math.Min(count, 4096));
            for (int i = 0; i < count; i++) list.Add(item());
            return list;
        }

        public Dictionary<K, V> ReadMap<K, V>(Func<K> key, Func<V> value) where K : notnull
        {
            var count = ReadMapHeader();
            var map = new Dictionary<K, V>();
            for (int i = 0; i < count; i++)
            {
                var k = key();
                map[k] = value();
            }
            return map;
        }

        public (string Name, bool HasPayload) ReadVariantHeader()
        {
            var b = _bytes[Pos];
            if (b is >= 0xa0 and <= 0xbf or 0xd9 or 0xda or 0xdb)
                return (ReadString(), false);
            var n = ReadMapHeader();
            if (n != 1) throw new InvalidDataException($"expected 1-entry enum map, got {n}");
            return (ReadString(), true);
        }

        public void SkipValue()
        {
            var b = ReadU8();
            if (b < 0x80 || b >= 0xe0 || b is 0xc0 or 0xc2 or 0xc3) return;
            if (b is >= 0xa0 and <= 0xbf) { ReadSlice(b & 0x1f); return; }
            if (b is >= 0x90 and <= 0x9f) { for (int i = 0; i < (b & 0x0f); i++) SkipValue(); return; }
            if (b is >= 0x80 and <= 0x8f) { for (int i = 0; i < (b & 0x0f) * 2; i++) SkipValue(); return; }
            switch (b)
            {
                case 0xc4 or 0xd9: ReadSlice((int)ReadBE(1)); break;
                case 0xc5 or 0xda: ReadSlice((int)ReadBE(2)); break;
                case 0xc6 or 0xdb: ReadSlice((int)ReadBE(4)); break;
                case 0xcc or 0xd0: ReadBE(1); break;
                case 0xcd or 0xd1: ReadBE(2); break;
                case 0xce or 0xd2 or 0xca: ReadBE(4); break;
                case 0xcf or 0xd3 or 0xcb: ReadBE(8); break;
                case 0xdc: { int n = (int)ReadBE(2); for (int i = 0; i < n; i++) SkipValue(); break; }
                case 0xdd: { int n = (int)ReadBE(4); for (int i = 0; i < n; i++) SkipValue(); break; }
                case 0xde: { int n = (int)ReadBE(2) * 2; for (int i = 0; i < n; i++) SkipValue(); break; }
                case 0xdf: { int n = (int)ReadBE(4) * 2; for (int i = 0; i < n; i++) SkipValue(); break; }
                default: throw new InvalidDataException($"unsupported msgpack tag 0x{b:x}");
            }
        }
    }

    public abstract record FieldPatch
    {
        public sealed record Value(byte[] Bytes) : FieldPatch;
        public sealed record Keyed(List<byte[]> Keys, List<(int Index, byte[] Value)> Changed) : FieldPatch;
    }

    public sealed record ViewDelta(bool Full, List<(string Name, FieldPatch Patch)> Fields)
    {
        public static ViewDelta Decode(byte[] bytes)
        {
            var r = new MsgPackReader(bytes);
            int fn = r.ReadArrayHeader();
            if (fn != 2) throw new InvalidDataException("expected 2 fields in ViewDelta");
            bool full = r.ReadBool();
            int count = r.ReadArrayHeader();
            var fields = new List<(string, FieldPatch)>(count);
            for (int i = 0; i < count; i++)
            {
                int cf = r.ReadArrayHeader();
                if (cf != 2) throw new InvalidDataException("expected 2 fields in ChangedField");
                var name = r.ReadString();
                var (variant, _) = r.ReadVariantHeader();
                if (variant == "Value")
                {
                    fields.Add((name, new FieldPatch.Value(r.ReadBytes())));
                }
                else if (variant == "Keyed")
                {
                    int kf = r.ReadArrayHeader();
                    if (kf != 2) throw new InvalidDataException("expected 2 fields in KeyedListPatch");
                    int kn = r.ReadArrayHeader();
                    var keys = new List<byte[]>(kn);
                    for (int k = 0; k < kn; k++) { r.ReadArrayHeader(); keys.Add(r.ReadBytes()); }
                    int cn = r.ReadArrayHeader();
                    var changed = new List<(int, byte[])>(cn);
                    for (int c = 0; c < cn; c++) { r.ReadArrayHeader(); changed.Add(((int)r.ReadUInt(), r.ReadBytes())); }
                    fields.Add((name, new FieldPatch.Keyed(keys, changed)));
                }
                else
                {
                    throw new InvalidDataException($"unknown FieldPatch variant {variant}");
                }
            }
            return new ViewDelta(full, fields);
        }
    }

    public sealed class ShellcoreConfig
    {
        public ulong? Schema { get; set; }
        public string? StorageDir { get; set; }
        public bool Record { get; set; }
        public uint WorkerThreads { get; set; }

        public byte[] Encode()
        {
            var w = new MsgPackWriter();
            w.WriteArrayHeader(4);
            if (Schema.HasValue) w.WriteUInt(Schema.Value); else w.WriteNil();
            if (StorageDir is not null) w.WriteString(StorageDir); else w.WriteNil();
            w.WriteBool(Record);
            w.WriteUInt(WorkerThreads);
            return w.ToArray();
        }
    }

    /// <summary>A value that the core reads and writes.</summary>
    public interface IShellcoreValue
    {
        void Encode(MsgPackWriter w);
    }

    public static class ShellcoreValueExtensions
    {
        public static byte[] ToMsgPack(this IShellcoreValue value)
        {
            var w = new MsgPackWriter();
            value.Encode(w);
            return w.ToArray();
        }
    }

    /// <summary>Splits the lines of a <c>text/event-stream</c> into its events.</summary>
    public sealed class ShellcoreSseParser
    {
        public sealed record Message(string Event, string Data, string Id);

        private string _event = "";
        private readonly List<string> _data = new();
        private string _lastId = "";

        /// <summary>Takes one line, and returns the event that it completes, if it completes one.</summary>
        public Message? Push(string line)
        {
            if (line.Length == 0)
            {
                var message = _data.Count == 0
                    ? null
                    : new Message(_event.Length == 0 ? "message" : _event, string.Join("\n", _data), _lastId);
                _event = "";
                _data.Clear();
                return message;
            }
            if (line.StartsWith(':')) return null;
            var colon = line.IndexOf(':');
            var field = colon < 0 ? line : line.Substring(0, colon);
            var value = colon < 0 ? "" : line.Substring(colon + 1);
            if (value.StartsWith(' ')) value = value.Substring(1);
            if (field == "event") _event = value;
            else if (field == "data") _data.Add(value);
            else if (field == "id") _lastId = value;
            return null;
        }
    }

    /// <summary>The value of <c>()</c>.</summary>
    public readonly record struct ShellcoreUnit;

    public static class ShellcoreCodec
    {
        /// <summary>The bytes that <paramref name="write"/> writes.</summary>
        public static byte[] Encode(Action<MsgPackWriter> write)
        {
            var w = new MsgPackWriter();
            write(w);
            return w.ToArray();
        }
    }

    public static class ShellcoreList
    {
        /// <summary>
        /// Makes <paramref name="items"/> hold the rows named by <paramref name="keys"/>: rows are
        /// moved, inserted, replaced and removed one by one, so that a list view keeps the rest.
        /// </summary>
        public static void Sync<T>(
            System.Collections.ObjectModel.ObservableCollection<T> items,
            List<string> current,
            List<string> keys,
            Dictionary<int, T> changed)
        {
            var wanted = new HashSet<string>(keys);
            for (var i = current.Count - 1; i >= 0; i--)
            {
                if (wanted.Contains(current[i])) continue;
                current.RemoveAt(i);
                items.RemoveAt(i);
            }
            for (var i = 0; i < keys.Count; i++)
            {
                var found = i < current.Count && current[i] == keys[i] ? i : current.IndexOf(keys[i]);
                if (found < 0)
                {
                    current.Insert(i, keys[i]);
                    items.Insert(i, changed[i]);
                    continue;
                }
                if (found != i)
                {
                    current.RemoveAt(found);
                    current.Insert(i, keys[i]);
                    items.Move(found, i);
                }
                if (changed.TryGetValue(i, out var row)) items[i] = row;
            }
        }
    }
}
