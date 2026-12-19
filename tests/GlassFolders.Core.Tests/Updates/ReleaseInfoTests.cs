using System.Security.Cryptography;
using System.Text;
using GlassFolders.Core.Updates;

namespace GlassFolders.Core.Tests.Updates;

public sealed class ReleaseInfoTests
{
    private const string Base = "https://github.com/Riekie3/Folder-Organizer/releases";

    private static string Json(string tag = "v1.4.0", bool draft = false, bool prerelease = false,
        string installer = "GlassFolders-Setup-v1.4.0.exe", string host = Base, long size = 1000, bool sums = true) =>
        $$"""
        {"tag_name":"{{tag}}","draft":{{(draft ? "true" : "false")}},"prerelease":{{(prerelease ? "true" : "false")}},
         "html_url":"{{Base}}/tag/{{tag}}",
         "assets":[{"name":"{{installer}}","size":{{size}},"browser_download_url":"{{host}}/download/{{tag}}/{{installer}}"}
         {{(sums ? $$""",{"name":"SHA256SUMS.txt","size":90,"browser_download_url":"{{Base}}/download/{{tag}}/SHA256SUMS.txt"}""" : "")}}]}
        """;

    [Fact]
    public void Parse_AFullRelease_GivesVersionAndLinks()
    {
        var release = ReleaseInfo.Parse(Json())!;

        Assert.Equal("1.4.0", release.VersionText);
        Assert.Equal($"{Base}/download/v1.4.0/GlassFolders-Setup-v1.4.0.exe", release.Installer.AbsoluteUri);
        Assert.Equal(1000, release.InstallerSize);
    }

    [Theory]
    [InlineData("v1.4.0-beta")]
    [InlineData("v1.4")]
    [InlineData("latest")]
    public void Parse_ATagThatIsNotAPlainVersion_IsNotOffered(string tag) => Assert.Null(ReleaseInfo.Parse(Json(tag)));

    [Fact]
    public void Parse_UnfinishedOrForeignReleases_AreNotOffered()
    {
        Assert.Null(ReleaseInfo.Parse(Json(draft: true)));
        Assert.Null(ReleaseInfo.Parse(Json(prerelease: true)));
        Assert.Null(ReleaseInfo.Parse(Json(sums: false)));
        Assert.Null(ReleaseInfo.Parse(Json(installer: "Other.exe")));
        Assert.Null(ReleaseInfo.Parse(Json(host: "https://example.com/releases")));
        Assert.Null(ReleaseInfo.Parse(Json(size: ReleaseInfo.MaxInstallerBytes + 1)));
        Assert.Null(ReleaseInfo.Parse("not json"));
        Assert.Null(ReleaseInfo.Parse("""{"message":"rate limited"}"""));
    }

    [Theory]
    [InlineData("1.3.0", true)]
    [InlineData("1.4.0", false)]
    [InlineData("1.5.0", false)]
    public void IsNewerThan_ComparesVersions(string current, bool newer) =>
        Assert.Equal(newer, ReleaseInfo.Parse(Json())!.IsNewerThan(Version.Parse(current + ".0")));

    [Fact]
    public void Matches_OnlyTheListedHashOfTheInstaller()
    {
        var release = ReleaseInfo.Parse(Json())!;
        byte[] bytes = Encoding.ASCII.GetBytes("installer");
        string hash = Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant();

        Assert.True(release.Matches($"{hash}  GlassFolders-Setup-v1.4.0.exe\r\n", new MemoryStream(bytes)));
        Assert.False(release.Matches($"{hash}  other.exe\r\n", new MemoryStream(bytes)));
        Assert.False(release.Matches($"{hash}  GlassFolders-Setup-v1.4.0.exe\r\n", new MemoryStream([1, 2, 3])));
    }
}
