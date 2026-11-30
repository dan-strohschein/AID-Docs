package l2

import (
	"embed"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"

	"github.com/dan-strohschein/aidkit/pkg/parser"
)

// Profile adapts the Layer 2 prompts to one source language. The mechanical
// parts (file extensions, test-file rules, trigger patterns) live here; the
// prose given to the generator agent lives in profiles/<lang>.md so it can be
// tuned without code changes.
type Profile struct {
	Lang       string   // canonical @lang value, e.g. "go", "gdscript"
	Aliases    []string // other @lang spellings that select this profile
	Display    string   // human name used in prompt headings
	Extensions []string // source file extensions, e.g. ".go"

	// IsTestFile reports whether a path (relative to the source dir) is a test.
	IsTestFile func(rel string) bool

	// Source patterns (plain substrings) that switch on the optional sections.
	ConcurrencyPatterns []string
	ErrorPatterns       []string

	// Prompt sections, loaded from profiles/<Lang>.md.
	Guidance    string // always included: what to look for in this language
	ErrorMap    string // included when the module has errors worth mapping
	Concurrency string // included when the source uses concurrency primitives
}

//go:embed profiles/*.md
var profileFS embed.FS

var profiles = []*Profile{
	{
		Lang: "go", Aliases: []string{"golang"}, Display: "Go",
		Extensions:          []string{".go"},
		IsTestFile:          func(rel string) bool { return strings.HasSuffix(rel, "_test.go") },
		ConcurrencyPatterns: []string{"sync.Mutex", "sync.RWMutex", "chan struct{}", "atomic."},
	},
	{
		Lang: "gdscript", Aliases: []string{"gd", "godot"}, Display: "GDScript (Godot 4)",
		Extensions: []string{".gd"},
		IsTestFile: func(rel string) bool {
			base := filepath.Base(rel)
			return strings.HasPrefix(base, "test_") || hasDir(rel, "test", "tests")
		},
		ConcurrencyPatterns: []string{"Mutex.new()", "Semaphore.new()", "Thread.new()", "WorkerThreadPool."},
		ErrorPatterns:       []string{"push_error(", "return ERR_", "-> Error", "assert("},
	},
	{
		Lang: "python", Aliases: []string{"py"}, Display: "Python",
		Extensions: []string{".py"},
		IsTestFile: func(rel string) bool {
			base := filepath.Base(rel)
			return strings.HasPrefix(base, "test_") || strings.HasSuffix(base, "_test.py") || base == "conftest.py" || hasDir(rel, "tests")
		},
		ConcurrencyPatterns: []string{"threading.", "asyncio.Lock", "multiprocessing.", "concurrent.futures"},
		ErrorPatterns:       []string{"raise ", "(Exception)", "Error(Exception)"},
	},
	{
		Lang: "typescript", Aliases: []string{"ts", "javascript", "js"}, Display: "TypeScript",
		Extensions: []string{".ts", ".tsx"},
		IsTestFile: func(rel string) bool {
			return strings.Contains(rel, ".test.") || strings.Contains(rel, ".spec.") || hasDir(rel, "__tests__")
		},
		ConcurrencyPatterns: []string{"Atomics.", "SharedArrayBuffer", "new Worker(", "Mutex"},
		ErrorPatterns:       []string{"throw new", "extends Error", "Promise.reject("},
	},
	{
		Lang: "csharp", Aliases: []string{"cs", "c#"}, Display: "C#",
		Extensions: []string{".cs"},
		IsTestFile: func(rel string) bool {
			return strings.HasSuffix(rel, "Tests.cs") || strings.HasSuffix(rel, "Test.cs") || hasDir(rel, "Tests", "tests")
		},
		ConcurrencyPatterns: []string{"lock (", "lock(", "SemaphoreSlim", "Interlocked.", "Monitor.", "ReaderWriterLock", "ConcurrentDictionary"},
		ErrorPatterns:       []string{"throw new", ": Exception"},
	},
	{
		Lang: "rust", Aliases: []string{"rs"}, Display: "Rust",
		Extensions: []string{".rs"},
		IsTestFile: func(rel string) bool {
			base := filepath.Base(rel)
			return base == "tests.rs" || strings.HasSuffix(base, "_test.rs") || strings.HasSuffix(base, "_tests.rs") || hasDir(rel, "tests", "benches")
		},
		ConcurrencyPatterns: []string{"Mutex<", "RwLock<", "Atomic", "mpsc::", "crossbeam", "thread::spawn", "rayon::", "unsafe impl Send", "unsafe impl Sync", "thread_local!"},
		ErrorPatterns:       []string{"Result<", "panic!(", ".unwrap()", ".expect(", "impl std::error::Error", "impl Error for", "thiserror"},
	},
	{
		Lang: "slang", Aliases: []string{"hlsl"}, Display: "Slang/HLSL shaders",
		Extensions: []string{".slang", ".slangh", ".hlsl", ".hlsli"},
		IsTestFile: func(rel string) bool {
			base := filepath.Base(rel)
			return strings.HasSuffix(base, "_test.slang") || hasDir(rel, "tests", "fixtures")
		},
		ConcurrencyPatterns: []string{"groupshared", "GroupMemoryBarrier", "AllMemoryBarrier", "DeviceMemoryBarrier", "Interlocked", "atomic", "Wave"},
		ErrorPatterns:       []string{"discard", "0xffffffff", "isnan(", "isinf(", "status"},
	},
}

// genericProfile is used for any @lang without a dedicated profile.
var genericProfile = &Profile{
	Lang: "generic", Display: "source",
	Extensions: []string{".go", ".py", ".ts", ".tsx", ".rs", ".cs", ".gd", ".slang", ".hlsl", ".java", ".kt", ".swift", ".aria"},
	IsTestFile: func(rel string) bool {
		base := filepath.Base(rel)
		return strings.HasSuffix(base, "_test.go") || strings.HasPrefix(base, "test_") || strings.Contains(base, ".test.") || hasDir(rel, "test", "tests")
	},
}

func init() {
	for _, p := range append(profiles, genericProfile) {
		data, err := profileFS.ReadFile("profiles/" + p.Lang + ".md")
		if err != nil {
			panic(fmt.Sprintf("l2: missing prompt profile for %s: %v", p.Lang, err))
		}
		sections := parseSections(string(data))
		p.Guidance = sections["guidance"]
		p.ErrorMap = sections["error_map"]
		p.Concurrency = sections["concurrency"]
	}
}

// ProfileFor returns the profile for a @lang value (case-insensitive), or the
// generic profile when the language has none.
func ProfileFor(lang string) *Profile {
	lang = strings.ToLower(strings.TrimSpace(lang))
	for _, p := range profiles {
		if p.Lang == lang {
			return p
		}
		for _, a := range p.Aliases {
			if a == lang {
				return p
			}
		}
	}
	return genericProfile
}

// ProfileForAid selects a profile from an AID file's @lang header.
func ProfileForAid(f *parser.AidFile) *Profile {
	if f == nil {
		return genericProfile
	}
	return ProfileFor(f.Header.Lang)
}

// Languages lists the languages with a dedicated profile.
func Languages() []string {
	var out []string
	for _, p := range profiles {
		out = append(out, p.Lang)
	}
	return out
}

// isSource reports whether rel is a non-test source file for this profile.
func (p *Profile) isSource(rel string) bool {
	ext := filepath.Ext(rel)
	for _, e := range p.Extensions {
		if ext == e {
			return !p.IsTestFile(filepath.ToSlash(rel))
		}
	}
	return false
}

// sourceContainsAny reports whether any of files (relative to sourceDir)
// contains one of patterns.
func sourceContainsAny(sourceDir string, files, patterns []string) bool {
	if len(patterns) == 0 {
		return false
	}
	for _, f := range files {
		data, err := os.ReadFile(filepath.Join(sourceDir, f))
		if err != nil {
			continue
		}
		content := string(data)
		for _, pat := range patterns {
			if strings.Contains(content, pat) {
				return true
			}
		}
	}
	return false
}

var sectionRe = regexp.MustCompile(`(?m)^<!--\s*([a-z_]+)\s*-->\s*$`)

// parseSections splits a profile file on "<!-- name -->" marker lines.
func parseSections(s string) map[string]string {
	out := map[string]string{}
	locs := sectionRe.FindAllStringSubmatchIndex(s, -1)
	for i, loc := range locs {
		end := len(s)
		if i+1 < len(locs) {
			end = locs[i+1][0]
		}
		name := s[loc[2]:loc[3]]
		out[name] = strings.TrimSpace(s[loc[1]:end]) + "\n\n"
	}
	return out
}

func hasDir(rel string, names ...string) bool {
	parts := strings.Split(filepath.ToSlash(rel), "/")
	for _, part := range parts[:len(parts)-1] {
		for _, n := range names {
			if part == n {
				return true
			}
		}
	}
	return false
}
