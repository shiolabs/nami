# nami's own: loads a tap's formula with Homebrew's formula code (Homebrew/brew's Library, at
# the commit nami pins) and runs its `install`, in nami's build sandbox on Linux, with no
# network (src/formulae/ruby.rs). casks/brew_env.rb comes before this.
#
#   ruby --disable=gems,rubyopt formula.rb json <Library> <name.rb> <scratch> <prefix> <out.json>
#     What the formula is, as nami plans it: its downloads, patches and what it depends on.
#   ruby --disable=gems,rubyopt formula.rb build <Library> <name.rb> <scratch> <prefix> <files.json>
#     Its keg, in <prefix>/Cellar, made by its own `install` from the downloads nami fetched
#     (files.json: address to file). What it depends on is in <prefix> already.

mode, library, file, scratch, prefix, arg = ARGV
abort "nami's formula.rb: #{mode.inspect} isn't json or build" unless %w[json build].include?(mode)

nami_brew_env(library, scratch, prefix)

begin
  nami_load_brew(library)
  require "json"
  require "formula"
  require "formulary"
  require "patch"
  require "download_strategy"

  name = File.basename(file, ".rb")
  # The formulae it names (`Formula["openssl@3"]`) are kegs here, not files of Homebrew's to
  # read: each is one with that name, at the version in the Cellar.
  stubs = Hash.new do |h, n|
    short = n.to_s.split("/").last
    at = Pathname(prefix)/"opt"/short
    version = at.exist? ? at.realpath.basename.to_s : "0"
    v, revision = version.match(/\A(.*?)(?:_(\d+))?\z/).captures
    klass = Class.new(Formula) do
      url "https://example.invalid/#{short}-#{v}.tar.gz"
      version v
      revision revision.to_i if revision
    end
    Object.const_set("NamiStub#{h.size}", klass)
    h[n] = klass.new(short, Pathname("/nowhere/#{short}.rb"), :stable)
  end
  Formula.define_singleton_method(:[]) { |n| stubs[n] }
  Formulary.define_singleton_method(:factory) { |ref, *_args, **_opts| stubs[ref.to_s] }

  # (There's no tap here to look for others in.)
  Formula.class_eval { define_method(:formula_names_for_glob) { |_glob| [] } }

  klass = Formulary.load_formula_from_path(name, Pathname(file), flags: [], ignore_errors: false)
  f = klass.new(name, Pathname(file), :stable)

  if mode == "json"
    raise "it has no stable version, only a development one" if f.stable.nil?

    external = ->(list) { list.select { |p| p.is_a?(ExternalPatch) }.map(&:resource) }
    download = lambda do |r, kind|
      specs = r.specs.dup
      strategy = r.download_strategy
      plain = strategy <= AbstractFileDownloadStrategy || strategy <= CurlDownloadStrategy
      { kind:, name: r.name.to_s, url: r.url.to_s, sha256: r.checksum&.hexdigest, git: strategy <= GitDownloadStrategy,
        plain:, revision: specs[:revision]&.to_s, tag: specs[:tag]&.to_s }
    end
    s = f.stable
    resources = s.resources.values.reject { |r| r.respond_to?(:test?) && r.test? }
    downloads = [download.call(s.resource, "source")]
    downloads += external.call(s.patches).map { |r| download.call(r, "patch") }
    resources.each do |r|
      downloads << download.call(r, "resource")
      downloads += external.call(r.patches).map { |q| download.call(q, "patch") }
    end
    # (Those Homebrew adds itself, its compiler, glibc and unpackers, are nami's to give.)
    deps = s.deps.reject { |d| d.implicit? || d.optional? || (d.test? && !d.build?) }
    out = {
      name:, desc: f.desc, homepage: f.homepage, license: f.license.is_a?(String) ? f.license : nil,
      versions: { stable: s.version.to_s }, revision: f.revision, keg_only: f.keg_only?,
      dependencies: deps.reject(&:build?).map(&:name).uniq, build_dependencies: deps.select(&:build?).map(&:name).uniq,
      requirements: s.requirements.reject { |r| r.test? }.map { |r| { name: r.name, version: (r.respond_to?(:version) ? r.version&.to_s : nil), contexts: r.tags.map(&:to_s) & %w[build test] } },
      bottle: (f.bottle_defined? ? { stable: f.bottle_hash } : nil),
      disabled: f.disabled?, disable_reason: f.disable_reason&.to_s, post_install_defined: f.post_install_defined?,
      post_install_steps: f.post_install_steps_defined? ? f.post_install_steps : [],
      downloads:
    }
    File.write(arg, JSON.generate(out))
    exit 0
  end

  # ---- build ----
  # nami's sandbox is around this whole process; Homebrew's own would be one inside it.
  require "sandbox"
  Sandbox.define_singleton_method(:use_for?) { |*_args, **_opts| false }
  given = JSON.parse(File.read(arg))
  take = lambda do |url|
    Pathname(given.fetch(url.to_s) { raise "it asks for #{url}, which it didn't name before; nami builds with no network" })
  end
  # (A failed step would log this computer's versions of curl and git, which it runs to ask.)
  require "system_config"
  SystemConfig.define_singleton_method(:dump_verbose_config) { |*_args| nil }
  # Its downloads are the files nami fetched and checked.
  local = Module.new do
    define_method(:fetch) { |**_o| take.call(url) }
    define_method(:cached_location) { take.call(url) }
    define_method(:symlink_location) { take.call(url) }
    define_method(:basename) { Pathname(File.basename(take.call(url).to_s)) }
    define_method(:resolved_url_and_basename) { |*_a, **_o| [url, File.basename(take.call(url).to_s)] }
    define_method(:clear_cache) { nil }
  end
  ObjectSpace.each_object(Class).select { |c| c <= AbstractFileDownloadStrategy }.each { |c| c.prepend(local) }

  ENV["PATH"] = ENV.fetch("NAMI_PATH")
  ENV["HOMEBREW_PATH"] = ENV["PATH"]
  ENV["HOMEBREW_MAKE_JOBS"] = ENV.fetch("NIX_BUILD_CORES", "1")
  ENV.delete("NAMI_PATH")
  require "extend/ENV"
  require "extend/pathname/write_mkpath_extension"
  require "build_options"
  require "options"
  f.build = BuildOptions.new(Options.new, f.options)
  ENV.activate_extensions!(env: "std")
  ENV.setup_build_environment(formula: f, cc: "gcc", build_bottle: false, bottle_arch: nil, debug_symbols: false)
  # (Homebrew's shims pick its own compilers; nami's compiler is on PATH as cc, c++, gcc, g++.)
  ENV["PATH"] = ENV["PATH"].split(":").reject { |d| d.include?("/shims/") }.join(":")
  { "CC" => "gcc", "CXX" => "g++", "OBJC" => "gcc", "OBJCXX" => "g++" }.each { |k, v| ENV[k] = v }
  ENV.delete("RUSTC_WRAPPER")
  # superenv's words, which formulae written for it use and the plain environment hasn't.
  %w[runtime_cpu_detection permit_arch_flags permit_weak_imports no_weak_imports no_fixup_chains O3 llvm_clang libxml2 set_debug_symbols].each do |w|
    ENV.define_singleton_method(w) { |*_a| nil } unless ENV.respond_to?(w)
  end
  # The whole of what a step says goes to nami's log, not to files.
  f.define_singleton_method(:verbose?) { true }

  f.logs.mkpath
  f.brew(fetch: false) do |_formula, _staging|
    f.patch
    f.prefix.mkpath
    Pathname.activate_extensions!
    f.install
    f.prefix.install_metafiles f.buildpath
  end
  raise "its install put nothing in place" if !f.prefix.directory? || f.prefix.children.empty?
rescue SystemExit
  raise
rescue Exception => e # rubocop:disable Lint/RescueException
  $stderr.puts e.backtrace.first(12) if ENV["NAMI_RUBY_TRACE"]
  said_failed(e)
end
