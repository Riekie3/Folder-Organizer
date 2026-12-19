using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Windows.Threading;
using GlassFolders.App.UI;
using GlassFolders.Core.Config;
using GlassFolders.Core.Updates;

namespace GlassFolders.App.Services;

/// <summary>
/// Looks for a newer release on GitHub and, once the user agrees, downloads its installer, checks it against the
/// release's checksums and runs it. Nothing is downloaded or run without that agreement.
/// </summary>
public sealed class UpdateService : IDisposable
{
    private static readonly TimeSpan FirstCheck = TimeSpan.FromMinutes(1);
    private static readonly TimeSpan BetweenChecks = TimeSpan.FromHours(24);
    private static readonly HttpClient Http = CreateClient();

    private readonly Func<bool> _checkAutomatically;
    private readonly DispatcherTimer _timer = new() { Interval = FirstCheck };
    private Version? _offered;
    private bool _busy;

    public UpdateService(Func<bool> checkAutomatically)
    {
        _checkAutomatically = checkAutomatically;
        _timer.Tick += async (_, _) =>
        {
            _timer.Interval = BetweenChecks;
            if (_checkAutomatically()) await CheckAsync(askedFor: false);
        };
        _timer.Start();
    }

    private static Version CurrentVersion => typeof(UpdateService).Assembly.GetName().Version ?? new Version(0, 0, 0);

    // Only a copy the installer put there can be updated by the installer.
    private static bool CanInstall =>
        !AppPaths.IsPortable && File.Exists(Path.Combine(AppContext.BaseDirectory, "unins000.exe"));

    /// <summary>
    /// Checks now. When the user asked, the answer is always shown; on the timer only a new version is, and only
    /// once until the app starts again.
    /// </summary>
    public async Task CheckAsync(bool askedFor)
    {
        if (_busy) return;
        _busy = true;
        try
        {
            var release = await GetLatestAsync();
            if (release is null || !release.IsNewerThan(CurrentVersion))
            {
                if (askedFor)
                    Tell(release is null ? "Updates could not be read" : "You're up to date",
                        release is null
                            ? "GitHub did not give a release that can be installed. Try again later."
                            : $"Version {CurrentVersion.ToString(3)} is the latest.",
                        release is null ? GlassMessageKind.Warning : GlassMessageKind.Success);
                return;
            }

            if (!askedFor && release.Version == _offered) return;
            _offered = release.Version;
            await OfferAsync(release);
        }
        catch (Exception ex) when (ex is HttpRequestException or TaskCanceledException or IOException
            or UnauthorizedAccessException or System.ComponentModel.Win32Exception)
        {
            DiagnosticService.Instance.LogWarn($"Update check failed: {ex.Message}");
            if (askedFor)
                Tell("Update failed", $"The update could not be completed.\n\n{ex.Message}", GlassMessageKind.Error);
        }
        finally
        {
            _busy = false;
        }
    }

    private static async Task<ReleaseInfo?> GetLatestAsync()
    {
        using var response = await Http.GetAsync(ReleaseInfo.LatestReleaseApi);
        if (response.StatusCode == HttpStatusCode.NotFound) return null;
        response.EnsureSuccessStatusCode();
        return ReleaseInfo.Parse(await response.Content.ReadAsStringAsync());
    }

    private static async Task OfferAsync(ReleaseInfo release)
    {
        bool install = CanInstall;
        var answer = GlassMessageBox.Show(null, $"GlassFolders {release.VersionText} is available",
            install
                ? $"You have {CurrentVersion.ToString(3)}. Updating downloads {release.InstallerSize / 1048576.0:0.0} MB, "
                  + "closes GlassFolders and opens it again. Your folders and settings are kept."
                : $"You have {CurrentVersion.ToString(3)}. This copy was not set up by the installer, "
                  + "so download the new version from its release page.",
            GlassMessageButtons.YesNo, GlassMessageKind.Question,
            yesLabel: install ? "Update now" : "Open page", noLabel: "Later");
        if (answer != GlassMessageResult.Yes) return;

        if (!install)
        {
            Process.Start(new ProcessStartInfo(release.Page.AbsoluteUri) { UseShellExecute = true });
            return;
        }

        string installer = await DownloadAsync(release);
        // The installer closes this app, replaces it and, because of /relaunch, starts it again.
        Process.Start(new ProcessStartInfo(installer, "/SILENT /SUPPRESSMSGBOXES /NORESTART /relaunch=1")
        {
            UseShellExecute = false,
        });
    }

    private static async Task<string> DownloadAsync(ReleaseInfo release)
    {
        string folder = Path.Combine(AppPaths.BaseLocalAppDataDir, "Updates");
        if (Directory.Exists(folder)) Directory.Delete(folder, recursive: true);
        Directory.CreateDirectory(folder);

        string checksums = await Http.GetStringAsync(release.Checksums);
        string path = Path.Combine(folder, release.InstallerName);

        using (var response = await Http.GetAsync(release.Installer, HttpCompletionOption.ResponseHeadersRead))
        {
            response.EnsureSuccessStatusCode();
            await using var source = await response.Content.ReadAsStreamAsync();
            await using var target = File.Create(path);
            var buffer = new byte[81920];
            long total = 0;
            int read;
            while ((read = await source.ReadAsync(buffer)) > 0)
            {
                total += read;
                if (total > release.InstallerSize) throw new IOException("The download is larger than the release says.");
                await target.WriteAsync(buffer.AsMemory(0, read));
            }
        }

        bool matches;
        using (var file = File.OpenRead(path)) matches = release.Matches(checksums, file);
        if (!matches)
        {
            File.Delete(path);
            throw new IOException("The download does not match the release's checksum, so it was not run.");
        }
        return path;
    }

    private static HttpClient CreateClient()
    {
        var client = new HttpClient { Timeout = TimeSpan.FromMinutes(5) };
        // GitHub refuses requests without a User-Agent.
        client.DefaultRequestHeaders.UserAgent.ParseAdd("GlassFolders");
        client.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json");
        return client;
    }

    private static void Tell(string title, string message, GlassMessageKind kind) =>
        GlassMessageBox.Show(null, title, message, kind: kind);

    public void Dispose() => _timer.Stop();
}
