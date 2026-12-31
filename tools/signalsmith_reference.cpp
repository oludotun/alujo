// Development oracle only. See docs/results/phase3/signalsmith.md.
// Include the unmodified 1.4.0 header with Signalsmith Linear 0.6.4.
#include <fstream>
#include <iostream>
#include "signalsmith-stretch.h"

int main(int argc, char **argv) {
    if (argc != 8) return 2;
    const int n = std::stoi(argv[3]), m = std::stoi(argv[4]);
    if (n < 4096 || m < n/2 || m > n*2) return 2;
    const double speed = double(n)/m;
    signalsmith::stretch::SignalsmithStretch<double> engine(42);
    engine.configure(2, 4096, 1024);
    engine.setTransposeSemitones(std::stod(argv[5])/100);
    engine.setFormantSemitones(std::stod(argv[6])/100, std::stoi(argv[7]) != 0);
    const int half = engine.outputLatency();
    if (half != 2048 || engine.inputLatency() != half) return 3;
    const int tail = int(std::round(half*speed));
    std::vector<double> x[2], y[2];
    std::ifstream in(argv[1], std::ios::binary);
    for (auto &v : x) v.resize(n + half + tail);
    for (auto &v : y) v.resize(m + half);
    for (int i=0; i<n; ++i) for (auto &v : x) {
        float s;
        if (!in.read(reinterpret_cast<char *>(&s), sizeof(s))) return 4;
        v[i] = s;
    }
    engine.seek(x, half, speed);
    double *input[] = {x[0].data()+half, x[1].data()+half};
    engine.process(input, n, y, m);
    for (auto &v : input) v += n;
    double *output[] = {y[0].data()+m, y[1].data()+m};
    engine.process(input, tail, output, half);
    std::ofstream out(argv[2], std::ios::binary);
    for (int i=half; i<m+half; ++i) for (const auto &v : y) {
        float s = float(v[i]);
        out.write(reinterpret_cast<char *>(&s), sizeof(s));
    }
    return out ? 0 : 5;
}
