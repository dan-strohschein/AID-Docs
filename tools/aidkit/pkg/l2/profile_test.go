package l2

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/dan-strohschein/aidkit/pkg/parser"
)

func TestProfileSelection(t *testing.T) {
	cases := map[string]string{
		"go": "go", "Go": "go", "golang": "go",
		"gdscript": "gdscript", "gd": "gdscript",
		"python": "python", "py": "python",
		"typescript": "typescript", "ts": "typescript",
		"csharp": "csharp", "c#": "csharp",
		"rust": "rust", "rs": "rust",
		"slang": "slang", "hlsl": "slang", "": "generic",
	}
	for lang, want := range cases {
		if got := ProfileFor(lang).Lang; got != want {
			t.Errorf("ProfileFor(%q) = %s, want %s", lang, got, want)
		}
	}
}

func TestEveryProfileHasAllSections(t *testing.T) {
	for _, p := range append(profiles, genericProfile) {
		for name, text := range map[string]string{"guidance": p.Guidance, "error_map": p.ErrorMap, "concurrency": p.Concurrency} {
			if strings.TrimSpace(text) == "" {
				t.Errorf("%s profile: empty %s section", p.Lang, name)
			}
		}
		if !strings.Contains(p.ErrorMap, "@error_map") || !strings.Contains(p.Concurrency, "@lock") {
			t.Errorf("%s profile: error_map/concurrency sections must show the AID block format", p.Lang)
		}
	}
}

func gdFixture(t *testing.T, playerSrc string) (string, *parser.AidFile) {
	t.Helper()
	dir := t.TempDir()
	for path, src := range map[string]string{
		"actors/player.gd":          playerSrc,
		"tests/test_player.gd":      "extends Node\n",
		".godot/cache/generated.gd": "extends Node\n",
		"actors/notes.md":           "x",
	} {
		full := filepath.Join(dir, path)
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(full, []byte(src), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	l1 := &parser.AidFile{
		Header: parser.Header{Module: "actors", Lang: "gdscript"},
		Entries: []parser.Entry{{Kind: "fn", Name: "Player.heal", Fields: map[string]parser.Field{
			"fn":          {Name: "fn", InlineValue: "Player.heal"},
			"sig":         {Name: "sig", InlineValue: "(self, amount: float) -> None"},
			"source_file": {Name: "source_file", InlineValue: "actors/player.gd"},
		}}},
	}
	return dir, l1
}

func TestGDScriptGeneratorPrompt(t *testing.T) {
	dir, l1 := gdFixture(t, "extends Node\nfunc heal(amount: float) -> void:\n\tpass\n")
	prompt, err := BuildGeneratorPrompt(l1, dir, nil)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"GDScript (Godot 4) codebase", "### GDScript (Godot 4) focus", "Lifecycle ordering", "- actors/player.gd"} {
		if !strings.Contains(prompt, want) {
			t.Errorf("prompt missing %q", want)
		}
	}
	// No errors/threads in this source: optional sections stay out, and no Go text leaks in.
	for _, unwanted := range []string{"@error_map", "@lock", "sync.Mutex", "error sentinels"} {
		if strings.Contains(prompt, unwanted) {
			t.Errorf("prompt should not contain %q", unwanted)
		}
	}
}

func TestGDScriptOptionalSectionsFromSource(t *testing.T) {
	src := "extends Node\nvar m := Mutex.new()\nfunc load_save() -> Error:\n\tpush_error(\"bad\")\n\treturn ERR_FILE_CORRUPT\n"
	dir, l1 := gdFixture(t, src)
	prompt, err := BuildGeneratorPrompt(l1, dir, nil)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"@error_map format (GDScript)", "stripped from release exports", "@lock format (GDScript)", "WorkerThreadPool"} {
		if !strings.Contains(prompt, want) {
			t.Errorf("prompt missing %q", want)
		}
	}
}

func TestListSourceFilesByProfile(t *testing.T) {
	dir, _ := gdFixture(t, "extends Node\n")
	files, err := listSourceFiles(dir, ProfileFor("gdscript"))
	if err != nil {
		t.Fatal(err)
	}
	if len(files) != 1 || files[0] != filepath.Join("actors", "player.gd") {
		t.Errorf("gdscript sources = %v (tests, .godot and non-.gd files must be skipped)", files)
	}
}

func TestGoPromptKeepsGoSections(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "store.go"), []byte("var mu sync.Mutex\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	l1 := &parser.AidFile{
		Header: parser.Header{Module: "store", Lang: "go"},
		Entries: []parser.Entry{{Kind: "fn", Name: "Get", Fields: map[string]parser.Field{
			"fn":          {Name: "fn", InlineValue: "Get"},
			"errors":      {Name: "errors", InlineValue: "ErrNotFound"},
			"source_file": {Name: "source_file", InlineValue: "store.go"},
		}}},
	}
	prompt, err := BuildGeneratorPrompt(l1, dir, nil)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"### Go focus", "error sentinels", "@kind <sync.Mutex | sync.RWMutex", "Classification values: retriable"} {
		if !strings.Contains(prompt, want) {
			t.Errorf("Go prompt missing %q", want)
		}
	}
	if strings.Contains(prompt, "Godot") {
		t.Error("Go prompt must not include GDScript guidance")
	}
}

func TestIncrementalPromptUsesProfile(t *testing.T) {
	dir, newL1 := gdFixture(t, "extends Node\n")
	oldL1 := &parser.AidFile{Header: newL1.Header}
	diff := DiffL1Aids(oldL1, newL1)
	prompt, err := BuildIncrementalGeneratorPrompt(newL1, &parser.AidFile{Header: newL1.Header}, diff, dir, nil)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(prompt, "INCREMENTAL update of a GDScript (Godot 4) codebase") || !strings.Contains(prompt, "Lifecycle ordering") {
		t.Error("incremental prompt should carry the GDScript profile")
	}
}

func TestRustTestFiles(t *testing.T) {
	p := ProfileFor("rust")
	for rel, want := range map[string]bool{
		"crates/render/src/renderer.rs":    true,
		"crates/render/src/tests.rs":       false,
		"crates/render/tests/frame.rs":     false,
		"crates/render/benches/cull.rs":    false,
		"crates/render/src/pass_tests.rs":  false,
		"crates/render/src/shader.wgsl.rs": true,
	} {
		if got := p.isSource(rel); got != want {
			t.Errorf("isSource(%q) = %v, want %v", rel, got, want)
		}
	}
}

func TestSlangTestFiles(t *testing.T) {
	p := ProfileFor("slang")
	for rel, want := range map[string]bool{
		"crates/render/shaders/gather.slang":       true,
		"crates/render/shaders/common.slangh":      true,
		"crates/render/shaders/legacy.hlsl":        true,
		"crates/render/tests/shaders/probe.slang":  false,
		"crates/shaders/tests/fixtures/mesh.slang": false,
		"crates/render/shaders/gather.rs":          false,
	} {
		if got := p.isSource(rel); got != want {
			t.Errorf("isSource(%q) = %v, want %v", rel, got, want)
		}
	}
}
