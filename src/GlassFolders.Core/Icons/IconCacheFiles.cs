using System.Security.Cryptography;
using System.Text;
using GlassFolders.Core.Models;

namespace GlassFolders.Core.Icons;

/// <summary>
/// Names of the icons saved on disk. A saved icon can be the only copy left, for example when the shortcut it was
/// read from has been deleted, so the name of an item's icon must not change between releases.
/// </summary>
public static class IconCacheFiles
{
    public const string Prefix = "v2-";
    private const string LowResolutionSuffix = "-low";

    /// <summary>The name an item's saved icon goes by. A chosen picture is added only when there is one.</summary>
    public static string Key(FolderItem item)
    {
        string source = Source(item);
        return Hash(string.IsNullOrEmpty(item.CustomIconPath) ? source : $"{source}:{item.CustomIconPath}");
    }

    public static string PathFor(string cacheDir, string key, bool lowResolution) =>
        Path.Combine(cacheDir, Prefix + key + (lowResolution ? LowResolutionSuffix : "") + ".png");

    /// <summary>
    /// Version 1.3.0 saved icons of items without a chosen picture under a different name. This moves such a file to
    /// the current name, unless the item's shortcut has gone and an earlier icon is still there: 1.3.0 could then
    /// only save a lesser one, so the earlier icon is kept.
    /// </summary>
    public static void AdoptVersion130Icon(FolderItem item, string cacheDir)
    {
        if (!string.IsNullOrEmpty(item.CustomIconPath)) return; // same name in 1.3.0

        string oldKey = Hash(Source(item) + ":");
        string key = Key(item);
        try
        {
            foreach (bool lowResolution in new[] { false, true })
            {
                string from = PathFor(cacheDir, oldKey, lowResolution);
                if (!File.Exists(from)) continue;

                bool hasEarlier = File.Exists(PathFor(cacheDir, key, false)) || File.Exists(PathFor(cacheDir, key, true));
                bool shortcutGone = !string.IsNullOrEmpty(item.ShortcutPath) && !File.Exists(item.ShortcutPath);
                if (hasEarlier && shortcutGone)
                {
                    File.Delete(from);
                    continue;
                }

                // Only one of the two sizes may remain, or the older one could be picked up first.
                File.Delete(PathFor(cacheDir, key, !lowResolution));
                File.Move(from, PathFor(cacheDir, key, lowResolution), overwrite: true);
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // The file stays where it is and is looked at again next time.
        }
    }

    private static string Source(FolderItem item) =>
        $"{item.Type}:{item.TargetPath}:{item.ShortcutPath}:{item.Aumid}:{item.IconLocation}:{item.IconIndex}";

    private static string Hash(string source) =>
        Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(source)))[..16];
}
