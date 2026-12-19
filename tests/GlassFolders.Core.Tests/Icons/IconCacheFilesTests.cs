using System.Security.Cryptography;
using System.Text;
using GlassFolders.Core.Icons;
using GlassFolders.Core.Models;

namespace GlassFolders.Core.Tests.Icons;

public sealed class IconCacheFilesTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("gf-iconcache-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    private static string Hash(string source) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(source)))[..16];

    private FolderItem Item(bool shortcutExists)
    {
        string shortcut = Path.Combine(_dir, "Game.url");
        if (shortcutExists) File.WriteAllText(shortcut, "x");
        return new FolderItem { Type = FolderItemType.Url, TargetPath = "steam://rungameid/1", ShortcutPath = shortcut };
    }

    private static string Version130Key(FolderItem item) =>
        Hash($"{item.Type}:{item.TargetPath}:{item.ShortcutPath}:{item.Aumid}:{item.IconLocation}:{item.IconIndex}:");

    private void Save(string key, bool low, string content) => File.WriteAllText(IconCacheFiles.PathFor(_dir, key, low), content);

    private string? Saved(FolderItem item) =>
        new[] { false, true }.Select(low => IconCacheFiles.PathFor(_dir, IconCacheFiles.Key(item), low))
            .Where(File.Exists).Select(File.ReadAllText).SingleOrDefault();

    // Saved icons may be the only copy left, so this naming must not change. If this fails, do not just update it.
    [Fact]
    public void Key_WithoutAChosenPicture_KeepsTheNamingUsedBefore130()
    {
        var item = new FolderItem { Type = FolderItemType.Url, TargetPath = "steam://rungameid/1", ShortcutPath = @"C:\Desktop\Game.url" };

        Assert.Equal(Hash(@"Url:steam://rungameid/1:C:\Desktop\Game.url:::0"), IconCacheFiles.Key(item));
    }

    [Fact]
    public void Key_ChangesWithTheChosenPicture()
    {
        var item = new FolderItem { TargetPath = "a.exe" };
        string plain = IconCacheFiles.Key(item);

        item.CustomIconPath = "picture.png";

        Assert.NotEqual(plain, IconCacheFiles.Key(item));
    }

    [Fact]
    public void Adopt_ShortcutGone_KeepsTheEarlierIcon()
    {
        var item = Item(shortcutExists: false);
        Save(IconCacheFiles.Key(item), false, "real");
        Save(Version130Key(item), true, "blank");

        IconCacheFiles.AdoptVersion130Icon(item, _dir);

        Assert.Equal("real", Saved(item));
        Assert.False(File.Exists(IconCacheFiles.PathFor(_dir, Version130Key(item), true)));
    }

    [Fact]
    public void Adopt_ShortcutPresent_TakesTheNewerIcon_EvenInTheOtherSize()
    {
        var item = Item(shortcutExists: true);
        Save(IconCacheFiles.Key(item), false, "older");
        Save(Version130Key(item), true, "newer");

        IconCacheFiles.AdoptVersion130Icon(item, _dir);

        Assert.Equal("newer", Saved(item));
    }

    [Fact]
    public void Adopt_OnlyAVersion130Icon_KeepsItEvenWithTheShortcutGone()
    {
        var item = Item(shortcutExists: false);
        Save(Version130Key(item), false, "only");

        IconCacheFiles.AdoptVersion130Icon(item, _dir);

        Assert.Equal("only", Saved(item));
    }

    [Fact]
    public void Adopt_NothingFrom130_LeavesTheEarlierIcon()
    {
        var item = Item(shortcutExists: true);
        Save(IconCacheFiles.Key(item), false, "real");

        IconCacheFiles.AdoptVersion130Icon(item, _dir);

        Assert.Equal("real", Saved(item));
    }
}
