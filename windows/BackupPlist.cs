// Minimal, read-only Apple plist reader for backup selection metadata.
// Supports XML and binary plist v00 without installing another runtime.
using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Xml;

namespace IPhoneThreadExporter
{
    public sealed class BackupPlist
    {
        private byte[] data;
        private ulong[] offsets;
        private int referenceSize;

        public static Dictionary<string, object> Read(string path)
        {
            FileInfo info = new FileInfo(path);
            if (info.Length > 16 * 1024 * 1024) throw new InvalidDataException("Backup metadata exceeds 16 MB.");
            byte[] bytes = File.ReadAllBytes(path);
            object result;
            if (bytes.Length >= 8 && Encoding.ASCII.GetString(bytes, 0, 8) == "bplist00")
                result = new BackupPlist { data = bytes }.ReadBinary();
            else
            {
                XmlReaderSettings settings = new XmlReaderSettings();
                settings.DtdProcessing = DtdProcessing.Ignore;
                settings.XmlResolver = null;
                XmlDocument document = new XmlDocument();
                document.XmlResolver = null;
                using (MemoryStream stream = new MemoryStream(bytes))
                using (XmlReader reader = XmlReader.Create(stream, settings)) document.Load(reader);
                XmlElement root = document.DocumentElement;
                if (root == null || root.Name != "plist") throw new InvalidDataException("Expected an Apple plist.");
                result = ReadXml(Elements(root)[0], 0);
            }
            Dictionary<string, object> dict = result as Dictionary<string, object>;
            if (dict == null) throw new InvalidDataException("Backup plist root is not a dictionary.");
            return dict;
        }

        private static List<XmlElement> Elements(XmlElement parent)
        {
            List<XmlElement> result = new List<XmlElement>();
            foreach (XmlNode child in parent.ChildNodes) if (child is XmlElement) result.Add((XmlElement)child);
            if (parent.Name == "plist" && result.Count != 1) throw new InvalidDataException("Invalid plist root.");
            return result;
        }

        private static object ReadXml(XmlElement element, int depth)
        {
            if (depth > 128) throw new InvalidDataException("Plist nesting is too deep.");
            List<XmlElement> children;
            switch (element.Name)
            {
                case "dict":
                    Dictionary<string, object> dict = new Dictionary<string, object>(StringComparer.Ordinal);
                    children = Elements(element);
                    if (children.Count % 2 != 0) throw new InvalidDataException("Unpaired plist key.");
                    for (int i = 0; i < children.Count; i += 2)
                    {
                        if (children[i].Name != "key") throw new InvalidDataException("Expected plist key.");
                        dict.Add(children[i].InnerText, ReadXml(children[i + 1], depth + 1));
                    }
                    return dict;
                case "array":
                    List<object> array = new List<object>();
                    children = Elements(element);
                    foreach (XmlElement child in children) array.Add(ReadXml(child, depth + 1));
                    return array.ToArray();
                case "string": return element.InnerText;
                case "date": return XmlConvert.ToDateTime(element.InnerText, XmlDateTimeSerializationMode.Utc);
                case "integer": return Int64.Parse(element.InnerText, System.Globalization.CultureInfo.InvariantCulture);
                case "real": return Double.Parse(element.InnerText, System.Globalization.CultureInfo.InvariantCulture);
                case "data": return Convert.FromBase64String(element.InnerText);
                case "true": return true;
                case "false": return false;
                default: throw new InvalidDataException("Unsupported plist element: " + element.Name);
            }
        }

        private object ReadBinary()
        {
            if (data.Length < 40) throw new InvalidDataException("Truncated binary plist.");
            int trailer = data.Length - 32;
            int offsetSize = data[trailer + 6];
            referenceSize = data[trailer + 7];
            ulong count = Number(trailer + 8, 8);
            ulong top = Number(trailer + 16, 8);
            ulong table = Number(trailer + 24, 8);
            if (offsetSize < 1 || offsetSize > 8 || referenceSize < 1 || referenceSize > 8 ||
                count == 0 || count > (ulong)data.Length || top >= count || table > (ulong)trailer ||
                count * (ulong)offsetSize > (ulong)trailer - table)
                throw new InvalidDataException("Invalid binary plist trailer.");
            offsets = new ulong[(int)count];
            for (int i = 0; i < offsets.Length; i++)
            {
                offsets[i] = Number((int)table + i * offsetSize, offsetSize);
                if (offsets[i] < 8 || offsets[i] >= table) throw new InvalidDataException("Invalid plist object offset.");
            }
            return ReadObject(top, 0);
        }

        private ulong Number(int at, int length)
        {
            Bounds(at, length);
            if (length < 1 || length > 8) throw new InvalidDataException("Invalid plist integer width.");
            ulong result = 0;
            for (int i = 0; i < length; i++) result = (result << 8) | data[at + i];
            return result;
        }

        private void Bounds(int at, int length)
        {
            if (at < 0 || length < 0 || at > data.Length - length) throw new InvalidDataException("Truncated plist object.");
        }

        private int Length(ref int at, int nibble)
        {
            if (nibble != 15) return nibble;
            Bounds(at, 1);
            byte marker = data[at++];
            if ((marker >> 4) != 1 || (marker & 15) > 3) throw new InvalidDataException("Invalid plist length.");
            int width = 1 << (marker & 15);
            ulong length = Number(at, width);
            at += width;
            if (length > (ulong)data.Length) throw new InvalidDataException("Oversized plist object.");
            return (int)length;
        }

        private object ReadObject(ulong reference, int depth)
        {
            if (reference >= (ulong)offsets.Length || depth > 128) throw new InvalidDataException("Invalid plist object reference.");
            int at = (int)offsets[(int)reference];
            byte marker = data[at++];
            int kind = marker >> 4;
            int nibble = marker & 15;
            if (kind == 0)
            {
                if (nibble == 0) return null;
                if (nibble == 8) return false;
                if (nibble == 9) return true;
            }
            if (kind == 1 && nibble <= 3) return unchecked((long)Number(at, 1 << nibble));
            if ((kind == 2 && (nibble == 2 || nibble == 3)) || (kind == 3 && nibble == 3))
            {
                int width = 1 << nibble;
                Bounds(at, width);
                byte[] bytes = new byte[width];
                Array.Copy(data, at, bytes, 0, width);
                if (BitConverter.IsLittleEndian) Array.Reverse(bytes);
                double number = width == 8 ? BitConverter.ToDouble(bytes, 0) : BitConverter.ToSingle(bytes, 0);
                if (kind == 3) return new DateTime(2001, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddSeconds(number);
                return number;
            }
            if (kind == 8 && nibble <= 7) return Number(at, nibble + 1);
            int length = Length(ref at, nibble);
            if (kind == 4 || kind == 5 || kind == 6)
            {
                int width = kind == 6 ? 2 : 1;
                Bounds(at, checked(length * width));
                if (kind == 5) return Encoding.ASCII.GetString(data, at, length);
                if (kind == 6) return Encoding.BigEndianUnicode.GetString(data, at, length * 2);
                byte[] result = new byte[length];
                Array.Copy(data, at, result, 0, length);
                return result;
            }
            if (kind == 10)
            {
                Bounds(at, checked(length * referenceSize));
                object[] result = new object[length];
                for (int i = 0; i < length; i++) result[i] = ReadObject(Number(at + i * referenceSize, referenceSize), depth + 1);
                return result;
            }
            if (kind == 13)
            {
                Bounds(at, checked(length * referenceSize * 2));
                Dictionary<string, object> result = new Dictionary<string, object>(StringComparer.Ordinal);
                for (int i = 0; i < length; i++)
                {
                    string key = ReadObject(Number(at + i * referenceSize, referenceSize), depth + 1) as string;
                    if (key == null) throw new InvalidDataException("Non-string plist key.");
                    result.Add(key, ReadObject(Number(at + (length + i) * referenceSize, referenceSize), depth + 1));
                }
                return result;
            }
            throw new InvalidDataException("Unsupported binary plist object.");
        }
    }
}
