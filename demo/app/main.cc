#include "app/build_info.h"

int core();
int feature();
int helper();

int main() {
  return core() + feature() + helper() == 3 * BUILD_INFO ? 0 : 1;
}
