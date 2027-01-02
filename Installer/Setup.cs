using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("Mini Browser Setup")]
[assembly: AssemblyProduct("Mini Browser")]
[assembly: AssemblyCompany("Andi Arsal Nur")]
[assembly: AssemblyDescription("Developer: Andi Arsal Nur")]
[assembly: AssemblyCopyright("Copyright © 2026 Andi Arsal Nur")]
[assembly: AssemblyVersion("1.0.0.0")]

/*
 * Installer Mini Browser, bergaya installer LLArchiver (splash, panel gambar di kiri,
 * garis gradasi, progress bar gradasi) tetapi tanpa pemilihan lokasi. Pilihannya hanya
 * cara pasang:
 *   - pengguna ini (default): %APPDATA%\MiniBrowser, HKCU, tanpa administrator
 *   - semua pengguna: Program Files\MiniBrowser, HKLM, butuh administrator (UAC)
 *
 *   MiniBrowser-Setup.exe                -> wizard
 *   MiniBrowser-Setup.exe /S             -> pasang senyap (pengguna ini)
 *       /ALLUSERS                        -> untuk semua pengguna (UAC)
 *       /NODESKTOP /NOSTARTMENU /NODEFAULT -> lewati ikon desktop / menu Start / pendaftaran browser default
 *       /lang=id|en                      -> bahasa installer
 *   Uninstall.exe /uninstall [/S]        -> hapus (data pengguna hanya dihapus bila diminta)
 */
namespace MiniBrowser.Setup
{
	// ====================================================================
	static class Program
	{
		[STAThread]
		static int Main(string[] args)
		{
			Options o = Options.Parse(args);
			Lang.Init(o.Lang);
			Application.EnableVisualStyles();
			Application.SetCompatibleTextRenderingDefault(false);

			Util.AllUsers = o.AllUsers;
			if (o.AllUsers && !Util.IsAdmin() && (o.Uninstall || o.Silent)) return Util.RelaunchElevated(args);

			if (o.Uninstall) return Uninstaller.Run(o);
			if (o.Silent) return Installer.RunSilent(o);
			if (!o.Auto) using (SplashForm splash = new SplashForm()) splash.ShowDialog();
			Application.Run(new SetupForm(o));
			return 0;
		}
	}

	// ====================================================================
	class Options
	{
		public bool Silent, Uninstall, NoDesktop, NoStartMenu, NoDefault, AllUsers, Auto, ForceRuntime;
		public string Lang, TmpDir;

		public static Options Parse(string[] args)
		{
			Options o = new Options();
			foreach (string a in args)
			{
				string u = a.ToUpperInvariant();
				if (u == "/S" || u == "/SILENT" || u == "/VERYSILENT") o.Silent = true;
				else if (u == "/UNINSTALL") o.Uninstall = true;
				else if (u == "/NODESKTOP") o.NoDesktop = true;
				else if (u == "/NOSTARTMENU") o.NoStartMenu = true;
				else if (u == "/NODEFAULT") o.NoDefault = true;
				else if (u == "/ALLUSERS") o.AllUsers = true;
				else if (u == "/RUNTIME") o.ForceRuntime = true;   // pasang WebView2 Runtime bawaan walau sistem sudah punya
				else if (u == "/AUTO") o.Auto = true;   // dipakai saat wizard memulai ulang dirinya sebagai administrator
				else if (u.StartsWith("/LANG=")) o.Lang = a.Substring(6).Trim('"').ToLowerInvariant();
				else if (u.StartsWith("/_TMP=")) o.TmpDir = a.Substring(6).Trim('"');
			}
			return o;
		}
	}

	// ====================================================================
	static class Lang
	{
		static bool id;
		public static void Init(string forced)
		{
			if (forced == "id") id = true;
			else if (forced == "en") id = false;
			else id = false; // bawaan: bahasa Inggris, sama seperti aplikasinya
		}
		public static string T(string indonesian, string english) { return id ? indonesian : english; }
	}

	// ====================================================================
	static class Res
	{
		public static byte[] Bytes(string name)
		{
			using (Stream s = Assembly.GetExecutingAssembly().GetManifestResourceStream(name))
			{
				if (s == null) return null;
				MemoryStream ms = new MemoryStream();
				byte[] b = new byte[81920]; int n;
				while ((n = s.Read(b, 0, b.Length)) > 0) ms.Write(b, 0, n);
				return ms.ToArray();
			}
		}

		public static Image Image(string name)
		{
			try { byte[] b = Bytes(name); if (b != null) return System.Drawing.Image.FromStream(new MemoryStream(b)); }
			catch (Exception) { }
			return null;
		}

		public static string Version()
		{
			byte[] b = Bytes("version.txt");
			return b == null ? "1.0" : System.Text.Encoding.UTF8.GetString(b).Trim();
		}
	}

	// ====================================================================
	static class Util
	{
		public const string AppName = "Mini Browser";
		public const string ExeName = "MiniBrowser.exe";
		public const string UninstallKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\MiniBrowser";
		public const string ClientKey = @"Software\Clients\StartMenuInternet\MiniBrowser";
		public const string UrlProgId = "MiniBrowserURL";

		[DllImport("shell32.dll")]
		static extern void SHChangeNotify(int eventId, int flags, IntPtr item1, IntPtr item2);

		/// <summary>Dipasang untuk semua pengguna komputer (Program Files, HKLM) atau hanya pengguna ini.</summary>
		public static bool AllUsers;

		public static RegistryKey Hive { get { return AllUsers ? Registry.LocalMachine : Registry.CurrentUser; } }

		public static bool IsAdmin()
		{
			try { return new System.Security.Principal.WindowsPrincipal(System.Security.Principal.WindowsIdentity.GetCurrent()).IsInRole(System.Security.Principal.WindowsBuiltInRole.Administrator); }
			catch (Exception) { return false; }
		}

		static string Quote(string s) { return s.IndexOf(' ') >= 0 && !s.StartsWith("\"") ? "\"" + s + "\"" : s; }

		/// <summary>Menjalankan ulang installer ini sebagai administrator (UAC). False bila ditolak.</summary>
		public static bool Elevate(string args)
		{
			try
			{
				ProcessStartInfo psi = new ProcessStartInfo(Application.ExecutablePath, args);
				psi.UseShellExecute = true;
				psi.Verb = "runas";
				Process.Start(psi);
				return true;
			}
			catch (Exception) { return false; }
		}

		public static int RelaunchElevated(string[] args)
		{
			List<string> q = new List<string>();
			foreach (string a in args) q.Add(Quote(a));
			if (Elevate(string.Join(" ", q.ToArray()))) return 0;
			MessageBox.Show(Lang.T("Dibatalkan: pemasangan untuk semua pengguna butuh izin administrator.", "Cancelled: installing for all users needs administrator permission."),
				"Mini Browser Setup", MessageBoxButtons.OK, MessageBoxIcon.Warning);
			return 1;
		}

		/// <summary>Folder program: %APPDATA%\MiniBrowser (pengguna ini; sama dengan folder data aplikasi) atau Program Files\MiniBrowser (semua pengguna).</summary>
		public static string InstallDir()
		{
			if (AllUsers) return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "MiniBrowser");
			string appdata = Environment.GetEnvironmentVariable("APPDATA");
			if (string.IsNullOrEmpty(appdata)) appdata = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
			return Path.Combine(appdata, "MiniBrowser");
		}

		public static string StartMenuLink() { return Path.Combine(Environment.GetFolderPath(AllUsers ? Environment.SpecialFolder.CommonPrograms : Environment.SpecialFolder.Programs), AppName + ".lnk"); }
		public static string DesktopLink() { return Path.Combine(Environment.GetFolderPath(AllUsers ? Environment.SpecialFolder.CommonDesktopDirectory : Environment.SpecialFolder.DesktopDirectory), AppName + ".lnk"); }

		public static void NotifyShell() { try { SHChangeNotify(0x08000000, 0, IntPtr.Zero, IntPtr.Zero); } catch (Exception) { } }

		static void SetProp(object com, string name, object value)
		{
			com.GetType().InvokeMember(name, BindingFlags.SetProperty, null, com, new object[] { value });
		}

		public static void CreateShortcut(string lnkPath, string target, string workDir, string description)
		{
			Directory.CreateDirectory(Path.GetDirectoryName(lnkPath));
			Type t = Type.GetTypeFromProgID("WScript.Shell");
			object sh = Activator.CreateInstance(t);
			object lnk = t.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, sh, new object[] { lnkPath });
			SetProp(lnk, "TargetPath", target);
			SetProp(lnk, "WorkingDirectory", workDir);
			SetProp(lnk, "Description", description);
			SetProp(lnk, "IconLocation", target + ",0");
			lnk.GetType().InvokeMember("Save", BindingFlags.InvokeMethod, null, lnk, null);
		}

		public static string FormatSize(long b)
		{
			if (b >= 1048576) return (b / 1048576.0).ToString("0.0") + " MB";
			return (b / 1024.0).ToString("0") + " KB";
		}

		public static bool SamePath(string a, string b)
		{
			try { return string.Equals(Path.GetFullPath(a).TrimEnd('\\'), Path.GetFullPath(b).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase); }
			catch (Exception) { return false; }
		}

		static void Set(string key, string name, string value)
		{
			using (RegistryKey k = Hive.CreateSubKey(key)) k.SetValue(name, value);
		}

		/// <summary>Mendaftarkan Mini Browser agar muncul di Pengaturan Windows > Aplikasi default.</summary>
		public static void RegisterBrowser(string exe)
		{
			string cmd = "\"" + exe + "\" \"%1\"";
			string cap = ClientKey + @"\Capabilities";
			Set(ClientKey, "", AppName);
			Set(cap, "ApplicationName", AppName);
			Set(cap, "ApplicationDescription", Lang.T("Browser mini berbasis Chromium, ditulis dalam Rust.", "A small Chromium-based browser written in Rust."));
			Set(cap, "ApplicationIcon", exe + ",0");
			Set(cap + @"\URLAssociations", "http", UrlProgId);
			Set(cap + @"\URLAssociations", "https", UrlProgId);
			Set(ClientKey + @"\DefaultIcon", "", exe + ",0");
			Set(ClientKey + @"\shell\open\command", "", "\"" + exe + "\"");
			Set(@"Software\RegisteredApplications", "MiniBrowser", cap);
			string cls = @"Software\Classes\" + UrlProgId;
			Set(cls, "", AppName + " URL");
			Set(cls, "URL Protocol", "");
			Set(cls + @"\DefaultIcon", "", exe + ",0");
			Set(cls + @"\shell\open\command", "", cmd);
			NotifyShell();
		}

		public static void UnregisterBrowser()
		{
			try { Hive.DeleteSubKeyTree(ClientKey, false); } catch (Exception) { }
			try { Hive.DeleteSubKeyTree(@"Software\Classes\" + UrlProgId, false); } catch (Exception) { }
			try { using (RegistryKey k = Hive.OpenSubKey(@"Software\RegisteredApplications", true)) if (k != null) k.DeleteValue("MiniBrowser", false); } catch (Exception) { }
			NotifyShell();
		}

		public static void OpenDefaultApps()
		{
			try { Process.Start(new ProcessStartInfo("ms-settings:defaultapps?registeredAppUser=MiniBrowser") { UseShellExecute = true }); }
			catch (Exception) { }
		}
	}

	// ====================================================================
	class InstallPlan
	{
		public bool Desktop, StartMenu, Default, Runtime;
	}

	static class Installer
	{
		/// <summary>Aplikasi ini dulu bernama Ardev Browser; datanya dipindahkan sekali, sama seperti yang dilakukan aplikasinya.</summary>
		static void MigrateOldData(string dir)
		{
			try
			{
				string old = Path.Combine(Path.GetDirectoryName(dir), "ArdevBrowser");
				if (Directory.Exists(old) && !Directory.Exists(dir)) Directory.Move(old, dir);
			}
			catch (Exception) { }
		}

		public static List<Process> Running(string dir)
		{
			List<Process> l = new List<Process>();
			string exe = Path.Combine(dir, Util.ExeName);
			foreach (Process p in Process.GetProcessesByName("MiniBrowser"))
			{
				try { if (string.Equals(p.MainModule.FileName, exe, StringComparison.OrdinalIgnoreCase)) l.Add(p); }
				catch (Exception) { }
			}
			return l;
		}

		public static bool EnsureClosed(string dir, bool silent)
		{
			for (int attempt = 0; attempt < 3; attempt++)
			{
				List<Process> run = Running(dir);
				if (run.Count == 0) return true;
				if (!silent)
				{
					DialogResult r = MessageBox.Show(Lang.T("Mini Browser sedang berjalan. Tutup aplikasinya agar pemasangan bisa dilanjutkan.\n\nTekan OK untuk menutupnya otomatis, atau Batal untuk kembali.",
						"Mini Browser is running. It must be closed to continue.\n\nPress OK to close it automatically, or Cancel to go back."),
						"Mini Browser Setup", MessageBoxButtons.OKCancel, MessageBoxIcon.Information);
					if (r != DialogResult.OK) return false;
				}
				foreach (Process p in run) { try { p.CloseMainWindow(); } catch (Exception) { } }
				Thread.Sleep(1500);
				foreach (Process p in Running(dir)) { try { p.Kill(); } catch (Exception) { } }
				Thread.Sleep(800);
			}
			return Running(dir).Count == 0;
		}

		/// <summary>Installer ini membawa WebView2 Runtime (runtime.zip).</summary>
		public static bool HasBundledRuntime()
		{
			using (Stream s = Assembly.GetExecutingAssembly().GetManifestResourceStream("runtime.zip")) return s != null;
		}

		/// <summary>WebView2 Runtime sudah terpasang di sistem (dipakai bersama Edge/Office).</summary>
		public static bool SystemHasRuntime()
		{
			const string key = @"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
			foreach (string path in new string[] { @"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}", key })
			{
				foreach (RegistryKey hive in new RegistryKey[] { Registry.LocalMachine, Registry.CurrentUser })
				{
					try
					{
						using (RegistryKey k = hive.OpenSubKey(path))
						{
							string v = k == null ? null : k.GetValue("pv") as string;
							if (!string.IsNullOrEmpty(v) && v != "0.0.0.0") return true;
						}
					}
					catch (Exception) { }
				}
			}
			return false;
		}

		public static long RuntimeBytes()
		{
			byte[] b = Res.Bytes("runtime.size");
			long n;
			return b != null && long.TryParse(System.Text.Encoding.ASCII.GetString(b).Trim(), out n) ? n : 0;
		}

		static void ExtractRuntime(string dir, Action<int, string> progress)
		{
			string target = Path.Combine(dir, "WebView2Runtime");
			string fresh = target + ".new";
			if (Directory.Exists(fresh)) Directory.Delete(fresh, true);
			using (Stream src = Assembly.GetExecutingAssembly().GetManifestResourceStream("runtime.zip"))
			using (ZipArchive zip = new ZipArchive(src, ZipArchiveMode.Read))
			{
				int count = zip.Entries.Count, i = 0;
				foreach (ZipArchiveEntry e in zip.Entries)
				{
					i++;
					if (e.Name.Length == 0) continue;
					string path = Path.GetFullPath(Path.Combine(fresh, e.FullName.Replace('/', Path.DirectorySeparatorChar)));
					if (!path.StartsWith(fresh + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase)) continue;
					Directory.CreateDirectory(Path.GetDirectoryName(path));
					using (Stream from = e.Open())
					using (FileStream to = new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.None))
					{
						byte[] buf = new byte[262144]; int n;
						while ((n = from.Read(buf, 0, buf.Length)) > 0) to.Write(buf, 0, n);
					}
					progress(10 + i * 70 / count, Lang.T("Menyalin WebView2 Runtime", "Copying WebView2 Runtime"));
				}
			}
			if (Directory.Exists(target)) Directory.Delete(target, true);
			Directory.Move(fresh, target);
			GrantAppPackages(target);
		}

		/// <summary>Syarat Microsoft untuk runtime bawaan versi 120 ke atas di Windows 10: proses
		/// WebView2 yang terisolasi harus boleh membaca foldernya (ALL APPLICATION PACKAGES dan
		/// ALL RESTRICTED APPLICATION PACKAGES), kalau tidak halaman web gagal tampil.</summary>
		static void GrantAppPackages(string folder)
		{
			DirectorySecurity security = Directory.GetAccessControl(folder);
			foreach (string sid in new[] { "S-1-15-2-1", "S-1-15-2-2" })
				security.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(sid), FileSystemRights.ReadAndExecute,
					InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit, PropagationFlags.None, AccessControlType.Allow));
			Directory.SetAccessControl(folder, security);
		}

		public static long PayloadBytes()
		{
			byte[] b = Res.Bytes("payload.size");
			long n;
			return b != null && long.TryParse(System.Text.Encoding.ASCII.GetString(b).Trim(), out n) ? n : 0;
		}

		public static void Install(InstallPlan p, Action<int, string> progress)
		{
			string dir = Util.InstallDir();
			string exe = Path.Combine(dir, Util.ExeName);
			if (!Util.AllUsers) MigrateOldData(dir);
			Directory.CreateDirectory(dir);

			// 1) salin program dari payload (terkompresi)
			long total = Math.Max(1, PayloadBytes());
			string tmp = exe + ".new";
			using (Stream src = Assembly.GetExecutingAssembly().GetManifestResourceStream("payload.bin"))
			{
				if (src == null) throw new InvalidDataException("Payload tidak ada.");
				using (DeflateStream z = new DeflateStream(src, CompressionMode.Decompress))
				using (FileStream dst = new FileStream(tmp, FileMode.Create, FileAccess.Write, FileShare.None))
				{
					byte[] buf = new byte[81920]; int n; long done = 0;
					while ((n = z.Read(buf, 0, buf.Length)) > 0)
					{
						dst.Write(buf, 0, n); done += n;
						progress((int)(done * (p.Runtime ? 10 : 80) / total), Lang.T("Menyalin ", "Copying ") + Util.ExeName);
					}
				}
			}
			if (File.Exists(exe)) File.Delete(exe);
			File.Move(tmp, exe);

			// 1b) WebView2 Runtime bawaan (hanya bila sistem belum punya)
			if (p.Runtime && HasBundledRuntime()) ExtractRuntime(dir, progress);

			// 2) uninstaller = salinan installer ini
			progress(82, Lang.T("Menulis uninstaller", "Writing uninstaller"));
			string unins = Path.Combine(dir, "Uninstall.exe");
			if (!Util.SamePath(Application.ExecutablePath, unins)) File.Copy(Application.ExecutablePath, unins, true);

			// 3) pintasan
			progress(86, Lang.T("Membuat pintasan", "Creating shortcuts"));
			if (p.StartMenu) Util.CreateShortcut(Util.StartMenuLink(), exe, dir, Util.AppName);
			if (p.Desktop) Util.CreateShortcut(Util.DesktopLink(), exe, dir, Util.AppName);

			// 4) Apps & features
			progress(92, Lang.T("Mendaftarkan aplikasi", "Registering application"));
			long size = 0;
			try { size = new FileInfo(exe).Length + new FileInfo(unins).Length; } catch (Exception) { }
			string uninsArgs = "/uninstall" + (Util.AllUsers ? " /allusers" : "");
			using (RegistryKey k = Util.Hive.CreateSubKey(Util.UninstallKey))
			{
				k.SetValue("DisplayName", Util.AppName);
				k.SetValue("DisplayVersion", Res.Version());
				k.SetValue("Publisher", "Andi Arsal Nur");
				k.SetValue("InstallLocation", dir);
				k.SetValue("DisplayIcon", exe + ",0");
				k.SetValue("UninstallString", "\"" + unins + "\" " + uninsArgs);
				k.SetValue("QuietUninstallString", "\"" + unins + "\" " + uninsArgs + " /S");
				k.SetValue("EstimatedSize", (int)(size / 1024), RegistryValueKind.DWord);
				k.SetValue("InstallDate", DateTime.Now.ToString("yyyyMMdd"));
				k.SetValue("NoModify", 1, RegistryValueKind.DWord);
				k.SetValue("NoRepair", 1, RegistryValueKind.DWord);
			}

			// 5) browser default (muncul di Pengaturan Windows > Aplikasi default)
			if (p.Default)
			{
				progress(96, Lang.T("Mendaftarkan sebagai browser", "Registering as a browser"));
				Util.RegisterBrowser(exe);
			}
			Util.NotifyShell();
			progress(100, Lang.T("Selesai", "Done"));
		}

		public static int RunSilent(Options o)
		{
			try
			{
				InstallPlan p = new InstallPlan();
				p.Desktop = !o.NoDesktop; p.StartMenu = !o.NoStartMenu; p.Default = !o.NoDefault;
				p.Runtime = HasBundledRuntime() && (o.ForceRuntime || !SystemHasRuntime());
				Util.AllUsers = o.AllUsers;
				if (!EnsureClosed(Util.InstallDir(), true)) return 2;
				Install(p, delegate(int pct, string msg) { });
				return 0;
			}
			catch (Exception) { return 1; }
		}
	}

	// ====================================================================
	static class Uninstaller
	{
		static string Q(string s) { return "\"" + s + "\""; }

		public static int Run(Options o)
		{
			// tahap 1: salin diri ke folder sementara (agar Uninstall.exe sendiri ikut terhapus), lalu jalankan di sana
			if (string.IsNullOrEmpty(o.TmpDir))
			{
				string dir = Path.GetDirectoryName(Application.ExecutablePath);
				string tmp = Path.Combine(Path.GetTempPath(), "minibrowser-unins-" + Guid.NewGuid().ToString("N").Substring(0, 8) + ".exe");
				File.Copy(Application.ExecutablePath, tmp, true);
				Process.Start(tmp, "/uninstall /_tmp=" + Q(dir) + (o.AllUsers ? " /allusers" : "") + (o.Silent ? " /S" : ""));
				return 0;
			}
			return Perform(o);
		}

		static int Perform(Options o)
		{
			string dir = o.TmpDir;
			string self = Application.ExecutablePath;
			try
			{
				// pengaman: hanya hapus jika memang folder instalasi yang terdaftar
				string reg = null;
				using (RegistryKey k = Util.Hive.OpenSubKey(Util.UninstallKey)) if (k != null) reg = k.GetValue("InstallLocation") as string;
				if (reg == null || !Util.SamePath(reg, dir) || !File.Exists(Path.Combine(dir, "Uninstall.exe")))
				{
					if (!o.Silent) MessageBox.Show(Lang.T("Instalasi Mini Browser yang terdaftar tidak ditemukan.", "No registered Mini Browser installation was found."), Util.AppName, MessageBoxButtons.OK, MessageBoxIcon.Information);
					return 1;
				}

				if (!o.Silent && MessageBox.Show(Lang.T("Hapus Mini Browser dari komputer ini?", "Remove Mini Browser from this computer?"), Util.AppName, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes)
					return 0;
				if (!Installer.EnsureClosed(dir, o.Silent)) return 2;

				List<string> failed = new List<string>();
				foreach (string name in new string[] { Util.ExeName, "Uninstall.exe", Util.ExeName + ".new" })
				{
					try { string f = Path.Combine(dir, name); if (File.Exists(f)) File.Delete(f); }
					catch (Exception) { failed.Add(name); }
				}
				try { string r = Path.Combine(dir, "WebView2Runtime"); if (Directory.Exists(r)) Directory.Delete(r, true); } catch (Exception) { failed.Add("WebView2Runtime"); }
				try { string l = Util.StartMenuLink(); if (File.Exists(l)) File.Delete(l); } catch (Exception) { }
				try { string l = Util.DesktopLink(); if (File.Exists(l)) File.Delete(l); } catch (Exception) { }
				Util.UnregisterBrowser();
				try { Util.Hive.DeleteSubKeyTree(Util.UninstallKey, false); } catch (Exception) { }
				Util.NotifyShell();

				// data pengguna (pengaturan, bookmark, riwayat, cookie) hanya dihapus bila diminta; bawaannya dipertahankan
				bool wipe = false;
				string data = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "MiniBrowser");
				if (Util.AllUsers)
				{
					// program ada di Program Files; yang bisa dihapus hanya data milik pengguna yang menjalankan uninstaller ini
					try { if (Directory.Exists(dir) && Directory.GetFileSystemEntries(dir).Length == 0) Directory.Delete(dir); } catch (Exception) { }
					dir = data;
				}
				if (Directory.Exists(dir))
				{
					if (!o.Silent)
						wipe = MessageBox.Show(Lang.T("Hapus juga data pengguna (pengaturan, bookmark, riwayat, cookie)?\n\nPilih Tidak untuk menyimpannya jika Anda ingin memasang lagi nanti.",
							"Also remove user data (settings, bookmarks, history, cookies)?\n\nChoose No to keep it if you plan to reinstall later."),
							Util.AppName, MessageBoxButtons.YesNo, MessageBoxIcon.Question, MessageBoxDefaultButton.Button2) == DialogResult.Yes;
					if (wipe) { try { Directory.Delete(dir, true); } catch (Exception) { failed.Add(dir); } }
					else { try { if (Directory.GetFileSystemEntries(dir).Length == 0) Directory.Delete(dir); } catch (Exception) { } }
				}

				if (!o.Silent)
					MessageBox.Show(failed.Count == 0
						? Lang.T("Mini Browser berhasil dihapus.", "Mini Browser was removed successfully.")
						: Lang.T("Mini Browser dihapus, tetapi beberapa file tidak bisa dihapus (sedang dipakai):\n", "Mini Browser was removed, but some files could not be deleted (in use):\n") + string.Join("\n", failed.ToArray()),
						Util.AppName, MessageBoxButtons.OK, MessageBoxIcon.Information);
				return 0;
			}
			finally
			{
				try
				{
					ProcessStartInfo psi = new ProcessStartInfo("cmd.exe", "/c ping 127.0.0.1 -n 3 >nul & del /f /q " + Q(self));
					psi.CreateNoWindow = true;
					psi.WindowStyle = ProcessWindowStyle.Hidden;
					psi.UseShellExecute = false;
					Process.Start(psi);
				}
				catch (Exception) { }
			}
		}
	}

	// ====================================================================
	/// <summary>Warna aksen sama dengan logo aplikasi, dan gaya kontrol datar.</summary>
	static class Accent
	{
		public static readonly Color Main = Color.FromArgb(0, 127, 172);        // biru logo
		public static readonly Color Highlight = Color.FromArgb(92, 201, 235);  // biru muda
		static readonly Color Hover = Color.FromArgb(226, 244, 251);
		static readonly Color Pressed = Color.FromArgb(197, 232, 246);
		static readonly Color Border = Color.FromArgb(214, 214, 214);

		public static void StyleButton(Button b, bool primary)
		{
			b.FlatStyle = FlatStyle.Flat;
			b.UseVisualStyleBackColor = false;
			b.Cursor = Cursors.Hand;
			b.FlatAppearance.BorderSize = 1;
			if (primary)
			{
				EventHandler paint = delegate
				{
					b.BackColor = b.Enabled ? Main : Color.FromArgb(225, 225, 225);
					b.ForeColor = Color.White;
					b.FlatAppearance.BorderColor = b.BackColor;
				};
				b.FlatAppearance.MouseOverBackColor = Color.FromArgb(32, 150, 196);
				b.FlatAppearance.MouseDownBackColor = Color.FromArgb(0, 96, 132);
				b.EnabledChanged += paint;
				paint(b, EventArgs.Empty);
			}
			else
			{
				b.BackColor = Color.White;
				b.FlatAppearance.BorderColor = Border;
				b.FlatAppearance.MouseOverBackColor = Hover;
				b.FlatAppearance.MouseDownBackColor = Pressed;
			}
		}

		public static void StyleCheck(CheckBox c)
		{
			bool hover = false;
			c.MouseEnter += delegate { hover = true; c.Invalidate(); };
			c.MouseLeave += delegate { hover = false; c.Invalidate(); };
			c.GotFocus += delegate { c.Invalidate(); };
			c.LostFocus += delegate { c.Invalidate(); };
			c.Paint += delegate(object sender, PaintEventArgs e)
			{
				Graphics g = e.Graphics;
				Color back = c.Parent != null ? c.Parent.BackColor : SystemColors.Control;
				g.Clear(back);
				int size = Math.Max(12, (int)Math.Round(c.Font.GetHeight(g) * 0.85f));
				Rectangle box = new Rectangle(1, (c.ClientSize.Height - size) / 2, size, size);
				using (SolidBrush b = new SolidBrush(c.Checked ? Main : Color.White)) g.FillRectangle(b, box);
				using (Pen p = new Pen(c.Checked || hover || c.Focused ? Main : Color.FromArgb(96, 96, 96), Math.Max(1f, size / 12f)))
					g.DrawRectangle(p, box);
				if (c.Checked)
				{
					g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
					using (Pen p = new Pen(Color.White, size / 7f))
						g.DrawLines(p, new PointF[] {
							new PointF(box.X + size * 0.2f, box.Y + size * 0.52f),
							new PointF(box.X + size * 0.42f, box.Y + size * 0.74f),
							new PointF(box.X + size * 0.82f, box.Y + size * 0.28f) });
					g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.None;
				}
				int x = box.Right + size / 2;
				TextRenderer.DrawText(g, c.Text, c.Font, new Rectangle(x, 0, c.ClientSize.Width - x, c.ClientSize.Height), SystemColors.ControlText,
					TextFormatFlags.Left | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis | TextFormatFlags.SingleLine);
			};
		}

		public static void FillGradient(Graphics g, RectangleF r)
		{
			if (r.Width <= 0 || r.Height <= 0) return;
			using (System.Drawing.Drawing2D.LinearGradientBrush b = new System.Drawing.Drawing2D.LinearGradientBrush(
				new RectangleF(r.X, r.Y, r.Width + 1, r.Height + 1), Main, Highlight, 0f))
				g.FillRectangle(b, r);
		}
	}

	/// <summary>Progress bar datar bergradasi; nilai 0-100 bergerak halus.</summary>
	class AccentProgressBar : Control
	{
		float shown;
		int target;
		readonly System.Windows.Forms.Timer timer = new System.Windows.Forms.Timer();

		public AccentProgressBar()
		{
			SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint |
				ControlStyles.OptimizedDoubleBuffer | ControlStyles.ResizeRedraw, true);
			timer.Interval = 15;
			timer.Tick += delegate
			{
				shown += (target - shown) * 0.25f;
				if (Math.Abs(target - shown) < 0.5f) { shown = target; timer.Stop(); }
				Invalidate();
			};
		}

		public int Value
		{
			get { return target; }
			set
			{
				target = Math.Max(0, Math.Min(100, value));
				if (target < shown) { shown = target; Invalidate(); }
				else timer.Start();
			}
		}

		protected override void Dispose(bool disposing)
		{
			if (disposing) timer.Dispose();
			base.Dispose(disposing);
		}

		protected override void OnPaint(PaintEventArgs e)
		{
			e.Graphics.Clear(Color.FromArgb(222, 222, 222));
			Accent.FillGradient(e.Graphics, new RectangleF(0, 0, Width * shown / 100f, Height));
		}
	}

	// ====================================================================
	/// <summary>Splash tanpa bingkai yang tampil 1 detik sebelum wizard.</summary>
	class SplashForm : Form
	{
		public SplashForm()
		{
			AutoScaleMode = AutoScaleMode.None;
			FormBorderStyle = FormBorderStyle.None;
			StartPosition = FormStartPosition.CenterScreen;
			ShowInTaskbar = false;
			TopMost = true;
			BackColor = Color.White;
			float k;
			using (Graphics g = Graphics.FromHwnd(IntPtr.Zero)) k = g.DpiX / 96f;
			ClientSize = new Size((int)(462 * k), (int)(190 * k));

			PictureBox pb = new PictureBox();
			pb.Dock = DockStyle.Fill;
			pb.SizeMode = PictureBoxSizeMode.Zoom;
			pb.BackColor = Color.White;
			pb.Image = Res.Image("splash.png");
			Controls.Add(pb);
			Paint += delegate(object sender, PaintEventArgs e) { e.Graphics.DrawRectangle(Pens.Silver, 0, 0, Width - 1, Height - 1); };

			System.Windows.Forms.Timer t = new System.Windows.Forms.Timer();
			t.Interval = 1000;
			t.Tick += delegate { t.Stop(); Close(); };
			Shown += delegate { t.Start(); };
		}
	}

	// ====================================================================
	class SetupForm : Form
	{
		readonly Options opt;
		Panel header, bottom, content;
		Label lblTitle, lblSub;
		Button btnNext, btnCancel;
		Panel[] pages = new Panel[3];
		int page = 0;
		bool installing, installed;
		float k = 1f;

		// halaman 0
		Label lblIntro, lblWhere, lblSpace; GroupBox grpTasks, grpMode;
		RadioButton rbUser, rbAll;
		bool relaunching;
		CheckBox chkDesktop, chkStart, chkDefault;
		// halaman 1
		AccentProgressBar bar; Label lblStatus;
		// halaman 2
		Label lblDone; CheckBox chkRun;
		bool wantDefault;

		int S(int v) { return (int)Math.Round(v * k); }

		public SetupForm(Options o)
		{
			opt = o;
			using (Graphics g = CreateGraphics()) k = g.DpiX / 96f;
			AutoScaleMode = AutoScaleMode.None;
			Font = new Font("Segoe UI", 9F);
			Text = "Mini Browser Setup";
			FormBorderStyle = FormBorderStyle.FixedDialog;
			MaximizeBox = false;
			StartPosition = FormStartPosition.CenterScreen;
			Size = new Size(S(640), S(520));
			try { Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath); } catch (Exception) { }

			header = new Panel(); header.Dock = DockStyle.Top; header.Height = S(66); header.BackColor = Color.White;
			lblTitle = new Label(); lblTitle.AutoSize = false; lblTitle.Font = new Font("Segoe UI", 13F, FontStyle.Bold);
			lblSub = new Label(); lblSub.AutoSize = false; lblSub.ForeColor = SystemColors.GrayText;
			header.Controls.Add(lblTitle); header.Controls.Add(lblSub);
			Panel line1 = new Panel(); line1.Dock = DockStyle.Top; line1.Height = S(3);
			line1.Paint += delegate(object sender, PaintEventArgs e) { Accent.FillGradient(e.Graphics, line1.ClientRectangle); };
			line1.Resize += delegate { line1.Invalidate(); };
			lblTitle.ForeColor = Accent.Main;

			content = new Panel(); content.Dock = DockStyle.Fill;
			Panel line2 = new Panel(); line2.Dock = DockStyle.Bottom; line2.Height = 1; line2.BackColor = SystemColors.ControlDark;
			bottom = new Panel(); bottom.Dock = DockStyle.Bottom; bottom.Height = S(54);
			btnNext = new Button(); btnNext.Click += NextClick;
			btnCancel = new Button(); btnCancel.Click += delegate { Close(); };
			bottom.Controls.Add(btnNext); bottom.Controls.Add(btnCancel);
			Controls.Add(content); Controls.Add(line2); Controls.Add(bottom); Controls.Add(line1); Controls.Add(header);
			AddSideImage();

			BuildPage0(); BuildPage1(); BuildPage2();
			Accent.StyleButton(btnNext, true);
			Accent.StyleButton(btnCancel, false);
			foreach (CheckBox c in new CheckBox[] { chkDesktop, chkStart, chkDefault, chkRun }) Accent.StyleCheck(c);
			content.Resize += delegate { LayoutAll(); };
			header.Resize += delegate { LayoutAll(); };
			bottom.Resize += delegate { LayoutAll(); };
			Go(0);
			LayoutAll();
			FormClosing += OnClosing;
			if (opt.Auto) Shown += delegate { StartInstall(); };
		}

		void AddSideImage()
		{
			Image img = Res.Image("side.png");
			if (img == null) return;
			Panel side = new Panel();
			side.Dock = DockStyle.Left;
			side.Width = S(128);
			side.BackColor = Color.White;
			PictureBox pb = new PictureBox();
			pb.Dock = DockStyle.Fill;
			pb.SizeMode = PictureBoxSizeMode.Zoom;
			pb.Image = img;
			side.Controls.Add(pb);
			Panel line = new Panel(); line.Dock = DockStyle.Left; line.Width = 1; line.BackColor = SystemColors.ControlDark;
			Controls.Add(line); Controls.Add(side);
		}

		Panel NewPage()
		{
			Panel p = new Panel(); p.Dock = DockStyle.Fill; p.Visible = false; content.Controls.Add(p); return p;
		}

		void BuildPage0()
		{
			Panel p = pages[0] = NewPage();
			lblIntro = new Label(); lblIntro.AutoSize = false;
			lblIntro.Text = Lang.T("Mini Browser siap dipasang. Pilih untuk siapa aplikasi ini dipasang; lokasinya sudah ditentukan.",
				"Mini Browser is ready to install. Choose who to install it for; the location is fixed.");
			grpMode = new GroupBox();
			grpMode.Text = Lang.T("Pasang untuk", "Install for");
			rbUser = new RadioButton(); rbUser.Checked = !opt.AllUsers; rbUser.FlatStyle = FlatStyle.System;
			rbUser.Text = Lang.T("Hanya pengguna ini (tanpa administrator)", "Only this user (no administrator needed)");
			rbAll = new RadioButton(); rbAll.Checked = opt.AllUsers; rbAll.FlatStyle = FlatStyle.System;
			rbAll.Text = Lang.T("Semua pengguna komputer ini (butuh izin administrator)", "All users of this computer (needs administrator permission)");
			rbUser.CheckedChanged += delegate { UpdateWhere(); };
			rbAll.CheckedChanged += delegate { UpdateWhere(); };
			if (opt.Auto) { rbUser.Enabled = false; rbAll.Enabled = false; }
			grpMode.Controls.Add(rbUser); grpMode.Controls.Add(rbAll);
			lblWhere = new Label(); lblWhere.AutoSize = false;
			lblWhere.ForeColor = Accent.Main; lblWhere.AutoEllipsis = true;
			lblSpace = new Label(); lblSpace.AutoSize = false; lblSpace.ForeColor = SystemColors.GrayText;
			lblSpace.Text = Lang.T("Dibutuhkan sekitar ", "About ") + Util.FormatSize(Installer.PayloadBytes() + SelfSize() + (Installer.HasBundledRuntime() && (opt.ForceRuntime || !Installer.SystemHasRuntime()) ? Installer.RuntimeBytes() : 0)) + Lang.T(" ruang disk.", " of disk space is required.");

			grpTasks = new GroupBox();
			grpTasks.Text = Lang.T("Tugas tambahan", "Additional tasks");
			chkDesktop = new CheckBox(); chkDesktop.Checked = !opt.NoDesktop;
			chkDesktop.Text = Lang.T("Buat ikon di Desktop", "Create a Desktop shortcut");
			chkStart = new CheckBox(); chkStart.Checked = !opt.NoStartMenu;
			chkStart.Text = Lang.T("Buat pintasan di menu Start", "Create a Start Menu shortcut");
			chkDefault = new CheckBox(); chkDefault.Checked = !opt.NoDefault;
			chkDefault.Text = Lang.T("Jadikan Mini Browser browser default", "Make Mini Browser the default browser");
			grpTasks.Controls.Add(chkDesktop); grpTasks.Controls.Add(chkStart); grpTasks.Controls.Add(chkDefault);
			p.Controls.Add(lblIntro); p.Controls.Add(grpMode); p.Controls.Add(lblWhere); p.Controls.Add(lblSpace); p.Controls.Add(grpTasks);
			UpdateWhere();
		}

		static long SelfSize()
		{
			try { return new FileInfo(Application.ExecutablePath).Length; } catch (Exception) { return 0; }
		}

		void UpdateWhere()
		{
			Util.AllUsers = rbAll != null && rbAll.Checked;
			lblWhere.Text = Lang.T("Lokasi: ", "Location: ") + Util.InstallDir();
		}

		void BuildPage1()
		{
			Panel p = pages[1] = NewPage();
			lblStatus = new Label(); lblStatus.AutoSize = false;
			bar = new AccentProgressBar();
			p.Controls.Add(lblStatus); p.Controls.Add(bar);
		}

		void BuildPage2()
		{
			Panel p = pages[2] = NewPage();
			lblDone = new Label(); lblDone.AutoSize = false; lblDone.Font = new Font("Segoe UI", 10F);
			chkRun = new CheckBox(); chkRun.Checked = true;
			chkRun.Text = Lang.T("Jalankan Mini Browser sekarang", "Launch Mini Browser now");
			p.Controls.Add(lblDone); p.Controls.Add(chkRun);
		}

		void LayoutAll()
		{
			int W = content.ClientSize.Width;
			if (W <= 0 || content.ClientSize.Height <= 0) return;
			int m = S(20), fw = W - 2 * m;

			lblTitle.SetBounds(S(24), S(6), header.ClientSize.Width - S(48), S(32));
			lblSub.SetBounds(S(26), S(38), header.ClientSize.Width - S(52), S(22));

			int bw = S(96), bh = S(30), gap = S(8), by = (bottom.ClientSize.Height - bh) / 2;
			int right = bottom.ClientSize.Width - S(20);
			btnCancel.SetBounds(right - bw, by, bw, bh);
			btnNext.SetBounds(right - 2 * bw - gap, by, bw, bh);

			lblIntro.SetBounds(m, S(12), fw, S(40));
			grpMode.SetBounds(m, S(54), fw, S(82));
			rbUser.SetBounds(S(16), S(22), fw - S(32), S(24));
			rbAll.SetBounds(S(16), S(48), fw - S(32), S(24));
			lblWhere.SetBounds(m, S(144), fw, S(20));
			lblSpace.SetBounds(m, S(166), fw, S(20));
			grpTasks.SetBounds(m, S(196), fw, S(112));
			chkDesktop.SetBounds(S(16), S(24), fw - S(32), S(24));
			chkStart.SetBounds(S(16), S(50), fw - S(32), S(24));
			chkDefault.SetBounds(S(16), S(76), fw - S(32), S(24));

			lblStatus.SetBounds(m, S(56), fw, S(22));
			bar.SetBounds(m, S(86), fw, S(24));

			lblDone.SetBounds(m, S(30), fw, S(80));
			chkRun.SetBounds(m, S(124), fw, S(24));
		}

		void Go(int n)
		{
			page = n;
			for (int i = 0; i < pages.Length; i++) pages[i].Visible = i == n;
			string[] titles = {
				Lang.T("Siap dipasang", "Ready to install"),
				Lang.T("Memasang...", "Installing..."),
				Lang.T("Pemasangan selesai", "Setup complete")
			};
			lblTitle.Text = "Mini Browser";
			lblSub.Text = titles[n] + "  -  " + Lang.T("oleh Andi Arsal Nur", "by Andi Arsal Nur");
			UpdateButtons();
		}

		void UpdateButtons()
		{
			btnCancel.Text = Lang.T("Batal", "Cancel");
			btnCancel.Visible = page == 0;
			btnNext.Enabled = true;
			switch (page)
			{
				case 0: btnNext.Text = Lang.T("Pasang", "Install"); break;
				case 1: btnNext.Text = Lang.T("Pasang", "Install"); btnNext.Enabled = false; break;
				case 2: btnNext.Text = Lang.T("Selesai", "Finish"); break;
			}
			AcceptButton = btnNext;
		}

		void NextClick(object sender, EventArgs e)
		{
			if (page == 0) StartInstall();
			else if (page == 2)
			{
				string exe = Path.Combine(Util.InstallDir(), Util.ExeName);
				if (wantDefault) Util.OpenDefaultApps();
				if (chkRun.Checked)
				{
					try { Process.Start(new ProcessStartInfo(exe) { WorkingDirectory = Util.InstallDir(), UseShellExecute = true }); }
					catch (Exception) { }
				}
				Close();
			}
		}

		void OnClosing(object sender, FormClosingEventArgs e)
		{
			if (installing) { e.Cancel = true; return; }
			if (page == 0 && !installed && !relaunching && e.CloseReason == CloseReason.UserClosing)
			{
				if (MessageBox.Show(Lang.T("Batalkan pemasangan Mini Browser?", "Cancel the Mini Browser setup?"), "Mini Browser Setup",
					MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) e.Cancel = true;
			}
		}

		void StartInstall()
		{
			InstallPlan p = new InstallPlan();
			p.Desktop = chkDesktop.Checked; p.StartMenu = chkStart.Checked; p.Default = chkDefault.Checked;
			p.Runtime = Installer.HasBundledRuntime() && (opt.ForceRuntime || !Installer.SystemHasRuntime());
			wantDefault = p.Default;
			Util.AllUsers = rbAll.Checked;

			// semua pengguna: ulangi sebagai administrator (UAC), langsung ke pemasangan dengan pilihan yang sama
			if (Util.AllUsers && !Util.IsAdmin())
			{
				string args = "/allusers /auto" + (p.Desktop ? "" : " /nodesktop") + (p.StartMenu ? "" : " /nostartmenu") + (p.Default ? "" : " /nodefault");
				if (Util.Elevate(args)) { relaunching = true; Close(); }
				else MessageBox.Show(Lang.T("Dibatalkan: pemasangan untuk semua pengguna butuh izin administrator.", "Cancelled: installing for all users needs administrator permission."),
					"Mini Browser Setup", MessageBoxButtons.OK, MessageBoxIcon.Warning);
				return;
			}
			if (!Installer.EnsureClosed(Util.InstallDir(), false)) return;

			installing = true;
			Go(1);
			bar.Value = 0;
			Thread t = new Thread(delegate()
			{
				Exception err = null;
				try
				{
					Installer.Install(p, delegate(int pct, string msg)
					{
						BeginInvoke((MethodInvoker)delegate { bar.Value = Math.Max(0, Math.Min(100, pct)); lblStatus.Text = msg; });
					});
				}
				catch (Exception ex) { err = ex; }
				BeginInvoke((MethodInvoker)delegate { InstallFinished(err); });
			});
			t.IsBackground = true;
			t.Start();
		}

		void InstallFinished(Exception err)
		{
			installing = false;
			if (err != null)
			{
				MessageBox.Show(Lang.T("Pemasangan gagal:\n\n", "Setup failed:\n\n") + err.Message, "Mini Browser Setup", MessageBoxButtons.OK, MessageBoxIcon.Error);
				Go(0);
				return;
			}
			installed = true;
			lblDone.Text = Lang.T("Mini Browser berhasil dipasang di:\n", "Mini Browser was installed successfully to:\n") + Util.InstallDir()
				+ (wantDefault ? Lang.T("\n\nPengaturan Windows akan dibuka agar Anda bisa memilih Mini Browser sebagai browser default.",
					"\n\nWindows Settings will open so you can choose Mini Browser as the default browser.") : "");
			Go(2);
		}
	}
}
