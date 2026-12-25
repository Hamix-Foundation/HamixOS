#include <chrono>
#include <filesystem>
#include <iostream>
#include <map>
#include <memory>
#include <mutex>
#include <sstream>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>

namespace {

struct Counted {
	static int alive;
	Counted() { ++alive; }
	~Counted() { --alive; }
};

int Counted::alive = 0;

Counted global_object;

int sum_in_threads(int count) {
	std::mutex lock;
	int sum = 0;
	std::vector<std::thread> threads;
	for (int i = 1; i <= count; i++)
		threads.emplace_back([&, i] {
			std::lock_guard<std::mutex> guard(lock);
			sum += i;
		});
	for (auto &thread : threads)
		thread.join();
	return sum;
}

std::string caught_message() {
	try {
		auto kept = std::make_unique<Counted>();
		throw std::runtime_error("boom");
	} catch (const std::exception &e) {
		return e.what();
	}
	return "nothing";
}

bool slept_long_enough() {
	auto start = std::chrono::steady_clock::now();
	std::this_thread::sleep_for(std::chrono::milliseconds(10));
	return std::chrono::steady_clock::now() - start >= std::chrono::milliseconds(10);
}

}

int main() {
	std::map<std::string, int> table{{"a", 1}, {"b", 2}};
	std::ostringstream report;
	report << "cxx-test: threads=" << sum_in_threads(4) << " map=" << table.size() << " float=" << 3.25
	       << " caught=" << caught_message() << " alive=" << Counted::alive << " slept=" << slept_long_enough()
	       << " root=" << std::filesystem::exists("/etc");
	std::cout << report.str() << std::endl;
	return 0;
}
