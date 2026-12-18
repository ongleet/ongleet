"""Private Unix socket relay for the standalone Linux latency fixture."""
import asyncio
import sys


async def serve(path, target, delay):
    async def forward(reader, writer):
        # Timestamp reads independently of delayed writes to preserve pipelining.
        queue = asyncio.Queue(maxsize=32)
        loop = asyncio.get_running_loop()

        async def receive():
            while True:
                data = await reader.read(65536)
                await queue.put((loop.time() + delay, data))
                if not data:
                    return

        async def send():
            while True:
                deadline, data = await queue.get()
                await asyncio.sleep(max(0, deadline - loop.time()))
                if not data:
                    writer.write_eof()
                    return
                writer.write(data)
                await writer.drain()

        async with asyncio.TaskGroup() as tasks:
            tasks.create_task(receive())
            tasks.create_task(send())

    async def connect(client, downstream):
        try:
            server, upstream = await asyncio.open_unix_connection(target)
            try:
                async with asyncio.TaskGroup() as tasks:
                    tasks.create_task(forward(client, upstream))
                    tasks.create_task(forward(server, downstream))
            finally:
                upstream.close()
        except* OSError:
            pass
        finally:
            downstream.close()

    listener = await asyncio.start_unix_server(connect, path)
    async with listener:
        await listener.serve_forever()


if __name__ == "__main__":
    asyncio.run(serve(sys.argv[1], sys.argv[2], int(sys.argv[3]) / 2000))
