import time

import httpx


def main():
    while True:
        print("Checking the queue", httpx.__version__, flush=True)
        time.sleep(30)


if __name__ == "__main__":
    main()
