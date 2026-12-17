# nami's own: loads a tap's cask file with Homebrew's cask code (Homebrew/brew's Library, at the
# commit nami pins) and nothing else of Homebrew's. nami runs it with Homebrew's portable Ruby (Linux's tests: any Ruby 4.0), as the
# person, in a sandbox (src/casks/ruby.rs); there's no Homebrew installed for it to use.
#
#   ruby --disable=gems,rubyopt cask.rb json <Library> <token.rb> <scratch> <out.json>
#     The JSON Homebrew's API has of the cask, as Homebrew makes it (generate-cask-api).
#   ruby --disable=gems,rubyopt cask.rb preflight|postflight <Library> <token.rb> <scratch> <staged> <appdir>
#     The cask's preflight (or postflight) blocks and steps, run on its staged download
#     (`staged_path`) and its apps (`appdir`), as Homebrew runs them.
#   ruby --disable=gems,rubyopt cask.rb steps <Library> <payload.json> <scratch> <staged> <appdir>
#     Steps of a cask from Homebrew's API (no file: `{"context": {name, token, version},
#     "steps": [...]}`), run by Homebrew's step code on the same places.
#
# Steps nami does itself (src/casks/steps.rs: quitting an app, a message) are left to nami.

require "rbconfig"

mode, library, file, scratch, *rest = ARGV
abort "nami's cask.rb: #{mode.inspect} isn't json, preflight, postflight, steps or loads" unless %w[json preflight postflight steps loads].include?(mode)
NAMI_OWN = %w[terminate_process warn].freeze

prefix = File.join(scratch, "prefix")
temp = File.join(scratch, "tmp")
[prefix, temp, File.join(scratch, "cache"), File.join(scratch, "logs"), File.join(scratch, "home")].each { |d| Dir.mkdir(d) unless Dir.exist?(d) }

# What Homebrew's `brew` sets before its Ruby starts (bin/brew, Library/Homebrew/brew.sh), for
# a Homebrew whose prefix is this scratch folder.
{
  "HOMEBREW_BREW_FILE" => File.join(File.dirname(library), "bin/brew"),
  "HOMEBREW_PREFIX" => prefix,
  "HOMEBREW_REPOSITORY" => File.dirname(library),
  "HOMEBREW_LIBRARY" => library,
  "HOMEBREW_CELLAR" => File.join(prefix, "Cellar"),
  "HOMEBREW_CASKROOM" => File.join(prefix, "Caskroom"),
  "HOMEBREW_CACHE" => File.join(scratch, "cache"),
  "HOMEBREW_LOGS" => File.join(scratch, "logs"),
  "HOMEBREW_TEMP" => temp,
  "HOMEBREW_DEFAULT_CACHE" => File.join(scratch, "cache"),
  "HOMEBREW_DEFAULT_LOGS" => File.join(scratch, "logs"),
  "HOMEBREW_DEFAULT_TEMP" => temp,
  "HOMEBREW_DEFAULT_PREFIX" => "/opt/homebrew",
  "HOMEBREW_DEFAULT_REPOSITORY" => "/opt/homebrew",
  "HOMEBREW_GENERIC_DEFAULT_PREFIX" => "/usr/local",
  "HOMEBREW_MACOS_ARM_DEFAULT_PREFIX" => "/opt/homebrew",
  "HOMEBREW_LINUX_DEFAULT_PREFIX" => "/home/linuxbrew/.linuxbrew",
  "HOMEBREW_USER_CONFIG_HOME" => File.join(scratch, "home"),
  "HOMEBREW_HOME" => File.join(scratch, "home"),
  "HOMEBREW_REQUIRED_RUBY_VERSION" => "4.0",
  "HOMEBREW_BUNDLER_VERSION" => "4.0.20",
  "HOMEBREW_HELP_MESSAGE" => "",
  "HOMEBREW_API_DEFAULT_DOMAIN" => "https://formulae.brew.sh/api",
  "HOMEBREW_BOTTLE_DEFAULT_DOMAIN" => "https://ghcr.io/v2/homebrew/core",
  "HOMEBREW_BREW_DEFAULT_GIT_REMOTE" => "https://github.com/Homebrew/brew",
  "HOMEBREW_CORE_DEFAULT_GIT_REMOTE" => "https://github.com/Homebrew/homebrew-core",
  "HOMEBREW_BREWED_CURL_PATH" => "/usr/bin/curl",
  "HOMEBREW_CURL_HEADER_FILE_MIN_VERSION" => "7.55.0",
  "HOMEBREW_MINIMUM_CURL_VERSION" => "7.41.0",
  "HOMEBREW_MINIMUM_GIT_VERSION" => "2.7.0",
  "HOMEBREW_LINUX_MINIMUM_GLIBC_VERSION" => "2.13",
  "HOMEBREW_USER_AGENT_CURL" => "Homebrew",
  "HOMEBREW_VERSION" => "7.0.21",
  "HOMEBREW_SYSTEM" => RbConfig::CONFIG["host_os"].include?("darwin") ? "Macintosh" : "Linux",
  "HOMEBREW_PROCESSOR" => RbConfig::CONFIG["host_cpu"].start_with?("arm", "aarch64") ? "arm64" : "x86_64",
  "HOMEBREW_PHYSICAL_PROCESSOR" => RbConfig::CONFIG["host_cpu"].start_with?("arm", "aarch64") ? "arm64" : "x86_64",
  # This Mac's macOS, as nami says it (NAMI_MACOS_VERSION).
  "HOMEBREW_OS_VERSION" => "macOS #{ENV.fetch("NAMI_MACOS_VERSION", "15.0")}",
  "HOMEBREW_MACOS_VERSION" => ENV.fetch("NAMI_MACOS_VERSION", "15.0"),
  "HOMEBREW_MACOS_NEWEST_UNSUPPORTED" => "28",
  "HOMEBREW_MACOS_NEWEST_SUPPORTED" => "27",
  "HOMEBREW_MACOS_OLDEST_SUPPORTED" => "15",
  "HOMEBREW_MACOS_OLDEST_ALLOWED" => "11",
  "HOMEBREW_PATH" => ENV.fetch("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
  "HOMEBREW_RUBY_WARNINGS" => "-W0",
  "HOMEBREW_RUBY_DISABLE_OPTIONS" => "--disable=gems,rubyopt",
  "HOMEBREW_BOOTSNAP_GEM_PATH" => "",
  "HOMEBREW_NO_BOOTSNAP" => "1",
  "HOMEBREW_NO_INSTALL_FROM_API" => "1",
  "HOMEBREW_NO_AUTO_UPDATE" => "1",
  "HOMEBREW_NO_ANALYTICS" => "1",
  "HOMEBREW_NO_ENV_HINTS" => "1",
  "HOMEBREW_NO_COLOR" => "1",
  "HOMEBREW_SKIP_INITIAL_GEM_INSTALL" => "1",
}.each { |k, v| ENV[k] = v }

# What failed, on one line nami shows (src/casks/ruby.rs): Ruby's own report is a backtrace.
def said_failed(e)
  $stderr.puts "nami-error: #{e.message.to_s.lines.first.to_s.strip} (#{e.class})"
  exit 1
end

begin
  $LOAD_PATH.unshift(File.join(library, "Homebrew"))
  # Ruby's bundled gems (fiddle, which Homebrew loads on a Mac, and the rest), as Homebrew's
  # portable Ruby has them (its portable_ruby_gems): after Homebrew's own vendored gems, which
  # come first. (`--disable=gems` leaves them out otherwise.)
  bundled = File.join(RbConfig::CONFIG["rubylibprefix"], "gems", RbConfig::CONFIG["ruby_version"])
  Dir[File.join(bundled, "gems", "*", "lib")].sort.each { |d| $LOAD_PATH << d }
  Dir[File.join(bundled, "extensions", "*", "#{RbConfig::CONFIG["ruby_version"]}*", "*")].sort.each { |d| $LOAD_PATH << d }
  require "global"
  require "cask/cask_loader"
  require "json"

  if mode == "loads"
    # (nami's tests, on Linux: every file Homebrew has for a Mac, loaded, to find a library it
    # needs that isn't here. Other errors are a Mac's own and left aside.)
    missing = []
    (Dir[File.join(library, "Homebrew", "{os/mac,extend/os/mac,cask}", "**", "*.rb")].sort + [File.join(library, "Homebrew", "utils/disclaim.rb")]).each do |f|
      require f
    rescue LoadError => e
      missing << "#{e.path || e.message} (#{f.delete_prefix("#{library}/Homebrew/")})" unless e.path.to_s.start_with?(library)
    rescue Exception # rubocop:disable Lint/RescueException
      nil
    end
    $stdout.puts missing
    exit(missing.empty? ? 0 : 1)
  elsif mode == "json"
    out = rest.fetch(0)
    # As Homebrew makes its API's JSON: its places as placeholders ($HOMEBREW_PREFIX, $APPDIR),
    # for the newest macOS on Apple silicon, with each other Mac's differences as `variations`.
    Cask::Cask.generating_hash!
    newest = MacOSVersion.new(HOMEBREW_MACOS_NEWEST_SUPPORTED).to_sym
    hash = Homebrew::SimulateSystem.with(os: newest, arch: :arm) do
      Cask::CaskLoader::FromPathLoader.new(file).load(config: nil).to_hash_with_variations
    end
    File.write(out, JSON.generate(hash))
  elsif mode == "steps"
    require "install_steps"
    staged, appdir = rest.fetch(0), rest.fetch(1)
    payload = JSON.parse(File.read(file))
    c = payload.fetch("context")
    # What Homebrew's steps read of their cask (as its cask_artifact.rb's InstallStepsContext).
    context = Struct.new(:name, :token, :arch, :version, :staged_path, :caskroom_path, :home, :temp, :config).new(
      c.fetch("name"), c.fetch("token"), nil, c.fetch("version"), Pathname(staged), Pathname(File.join(prefix, "Caskroom", c.fetch("token"))),
      Pathname(Dir.home), Pathname(temp), Cask::Config.new(explicit: { appdir: appdir }),
    )
    steps = payload.fetch("steps").reject { |s| NAMI_OWN.include?(s["type"]) }
    Homebrew::InstallSteps::Runner.new(context:, command: SystemCommand).run(steps, phase: :install)
  else
    staged, appdir = rest.fetch(0), rest.fetch(1)
    cask = Cask::CaskLoader::FromPathLoader.new(file).load(config: Cask::Config.new(explicit: { appdir: appdir }))
    # Its staged path is the download nami unpacked.
    caskroom = File.join(prefix, "Caskroom", cask.token)
    FileUtils.mkdir_p(caskroom)
    link = File.join(caskroom, cask.version.to_s)
    File.symlink(staged, link) unless File.exist?(link)
    # nami's sandbox is around this whole process; Homebrew's own would be one inside it.
    Sandbox.define_singleton_method(:use_for?) { |*_args, **_opts| false }
    kinds = if mode == "preflight"
      [Cask::Artifact::PreflightBlock, Cask::Artifact::PreflightSteps]
    else
      [Cask::Artifact::PostflightBlock, Cask::Artifact::PostflightSteps]
    end
    cask.artifacts.select { |a| kinds.any? { |k| a.is_a?(k) } }.each do |a|
      if a.is_a?(Cask::Artifact::AbstractInstallSteps)
        steps = a.steps.reject { |s| NAMI_OWN.include?(s["type"]) }
        Homebrew::InstallSteps::Runner.new(context: cask, command: SystemCommand).run(steps, phase: :install)
      else
        a.install_phase(command: SystemCommand, verbose: true, force: false)
      end
    end
  end
rescue SystemExit
  raise
rescue Exception => e # rubocop:disable Lint/RescueException
  said_failed(e)
end
