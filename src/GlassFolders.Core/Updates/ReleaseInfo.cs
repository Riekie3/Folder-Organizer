using System.Security.Cryptography;
using System.Text.Json;

namespace GlassFolders.Core.Updates;

/// <summary>A published release that can be installed.</summary>
public sealed record ReleaseInfo(Version Version, Uri Page, Uri Installer, Uri Checksums, long InstallerSize)
{
    public const string Repository = "Riekie3/Folder-Organizer";
    public const string ChecksumsName = "SHA256SUMS.txt";

    /// <summary>A release asset larger than this is not one of ours.</summary>
    public const long MaxInstallerBytes = 200 * 1024 * 1024;

    public static Uri LatestReleaseApi { get; } = new($"https://api.github.com/repos/{Repository}/releases/latest");

    public string VersionText => Version.ToString(3);
    public string InstallerName => NameFor(Version);

    private static string NameFor(Version version) => $"GlassFolders-Setup-v{version.ToString(3)}.exe";

    /// <summary>
    /// Reads GitHub's "latest release" answer. Null when it is a draft or pre-release, has no version tag, or does
    /// not carry both the installer and its checksums from this repository.
    /// </summary>
    public static ReleaseInfo? Parse(string json)
    {
        try
        {
            using var document = JsonDocument.Parse(json);
            var root = document.RootElement;
            if (root.GetProperty("draft").GetBoolean() || root.GetProperty("prerelease").GetBoolean()) return null;
            if (ParseTag(root.GetProperty("tag_name").GetString()) is not { } version) return null;

            Uri? installer = null, checksums = null;
            long size = 0;
            foreach (var asset in root.GetProperty("assets").EnumerateArray())
            {
                string? name = asset.GetProperty("name").GetString();
                if (ReleaseLink(asset.GetProperty("browser_download_url").GetString()) is not { } link) continue;

                if (string.Equals(name, NameFor(version), StringComparison.OrdinalIgnoreCase))
                {
                    installer = link;
                    size = asset.GetProperty("size").GetInt64();
                }
                else if (name == ChecksumsName)
                {
                    checksums = link;
                }
            }

            if (installer is null || checksums is null || size <= 0 || size > MaxInstallerBytes) return null;
            if (ReleaseLink(root.GetProperty("html_url").GetString()) is not { } page) return null;
            return new ReleaseInfo(version, page, installer, checksums, size);
        }
        catch (Exception ex) when (ex is JsonException or KeyNotFoundException or InvalidOperationException or FormatException)
        {
            return null;
        }
    }

    /// <summary>"v1.4.0" or "1.4.0". Anything else, such as "v1.4.0-beta", is not offered.</summary>
    public static Version? ParseTag(string? tag)
    {
        if (tag is null) return null;
        string text = tag.StartsWith('v') ? tag[1..] : tag;
        return Version.TryParse(text, out var version) && version.Build >= 0 && version.Revision < 0 ? version : null;
    }

    public bool IsNewerThan(Version current) =>
        Version > new Version(current.Major, current.Minor, Math.Max(current.Build, 0));

    /// <summary>True when <paramref name="file"/> has the hash the checksum list gives for the installer.</summary>
    public bool Matches(string checksumList, Stream file)
    {
        foreach (string line in checksumList.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            string[] parts = line.Split(' ', 2, StringSplitOptions.TrimEntries);
            if (parts.Length != 2 || !string.Equals(parts[1].TrimStart('*'), InstallerName, StringComparison.OrdinalIgnoreCase)) continue;

            return string.Equals(parts[0], Convert.ToHexString(SHA256.HashData(file)), StringComparison.OrdinalIgnoreCase);
        }
        return false;
    }

    private static Uri? ReleaseLink(string? text) =>
        Uri.TryCreate(text, UriKind.Absolute, out var uri)
        && uri.Scheme == Uri.UriSchemeHttps
        && uri.Host == "github.com"
        && uri.AbsolutePath.StartsWith($"/{Repository}/releases/", StringComparison.OrdinalIgnoreCase)
            ? uri
            : null;
}
