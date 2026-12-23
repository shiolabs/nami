# nami's own, shared by cask.rb and formula.rb, which nami runs with this before them.

require "rbconfig"

# What Homebrew's `brew` sets before its Ruby starts (bin/brew, Library/Homebrew/brew.sh), for
# a Homebrew whose prefix is `prefix` and whose other folders are in `scratch`.
def nami_brew_env(library, scratch, prefix)
  temp = File.join(scratch, "tmp")
  [prefix, temp, File.join(scratch, "cache"), File.join(scratch, "logs"), File.join(scratch, "home")].each { |d| Dir.mkdir(d) unless Dir.exist?(d) }
  linux = !RbConfig::CONFIG["host_os"].include?("darwin")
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
    "HOMEBREW_OS_VERSION" => linux ? "Linux" : "macOS #{ENV.fetch("NAMI_MACOS_VERSION", "15.0")}",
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
end

# Homebrew's code and the libraries it loads, found.
def nami_load_brew(library)
  $LOAD_PATH.unshift(File.join(library, "Homebrew"))
  # Ruby's bundled gems (fiddle, which Homebrew loads on a Mac, and the rest), as Homebrew's
  # portable Ruby has them (its portable_ruby_gems): after Homebrew's own vendored gems, which
  # come first. (`--disable=gems` leaves them out otherwise.)
  bundled = File.join(RbConfig::CONFIG["rubylibprefix"], "gems", RbConfig::CONFIG["ruby_version"])
  Dir[File.join(bundled, "gems", "*", "lib")].sort.each { |d| $LOAD_PATH << d }
  Dir[File.join(bundled, "extensions", "*", "#{RbConfig::CONFIG["ruby_version"]}*", "*")].sort.each { |d| $LOAD_PATH << d }
  require "global"
end

# What failed, on one line nami shows (src/casks/ruby.rs): Ruby's own report is a backtrace.
def said_failed(e)
  $stderr.puts "nami-error: #{e.message.to_s.lines.first.to_s.strip} (#{e.class})"
  exit 1
end

