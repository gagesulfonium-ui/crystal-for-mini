// Local-only oracle: loads every built-in library CIF with the audited C++
// kernel and writes one deterministic TSV row per structure. Used only to
// compare the Rust rewrite against the original; never shipped in the app.
#include "core/Parsers.h"
#include "core/Structure.h"
#include "core/Text.h"

#include <algorithm>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <string>
#include <vector>

namespace fs = std::filesystem;

static std::string Esc(std::string s) {
    for (char& c : s) {
        if (c == '\t' || c == '\n' || c == '\r') c = ' ';
    }
    return s;
}

int wmain(int argc, wchar_t** argv) {
    if (argc < 3) {
        std::wcerr << L"usage: CrystalOracle <library-dir> <out.tsv>\n";
        return 2;
    }
    const fs::path library(argv[1]);
    const fs::path output(argv[2]);
    std::vector<fs::path> files;
    for (const auto& entry : fs::directory_iterator(library)) {
        if (!entry.is_regular_file()) continue;
        if (entry.path().extension() == L".cif") files.push_back(entry.path());
    }
    std::sort(files.begin(), files.end());
    std::ofstream out(output, std::ios::binary);
    if (!out) return 1;
    out << "file\tatoms\tsites\tbonds\tsg_number\tsg_name\tformula\tcell_contents\ta\tb\tc\talpha\tbeta\tgamma\tvolume\tperiodic\ttruncated\n";
    int failures = 0;
    for (const fs::path& file : files) {
        cx::Structure s;
        cx::ParseError err;
        const bool ok = cx::LoadStructureFile(file.wstring(), s, err, cx::ParseOptions{});
        if (!ok) {
            ++failures;
            out << Esc(file.filename().string()) << "\tERROR\t" << Esc(err.message) << "\n";
            continue;
        }
        out << Esc(file.filename().string()) << '\t' << s.atoms.size() << '\t' << s.sites.size() << '\t'
            << s.bonds.size() << '\t' << s.spaceGroupNumber << '\t' << Esc(s.spaceGroupName) << '\t'
            << Esc(s.formula) << '\t' << Esc(s.cellContents) << '\t'
            << cx::FormatFixed(s.cell.a, 6) << '\t' << cx::FormatFixed(s.cell.b, 6) << '\t'
            << cx::FormatFixed(s.cell.c, 6) << '\t' << cx::FormatFixed(s.cell.alpha, 6) << '\t'
            << cx::FormatFixed(s.cell.beta, 6) << '\t' << cx::FormatFixed(s.cell.gamma, 6) << '\t'
            << cx::FormatFixed(s.cell.volume, 6) << '\t' << (s.periodic ? 1 : 0) << '\t'
            << (s.truncated ? 1 : 0) << '\n';
    }
    out.flush();
    std::cout << "files=" << files.size() << " failures=" << failures << "\n";
    return failures == 0 ? 0 : 1;
}
