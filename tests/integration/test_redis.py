import os

import pytest
from galactus.events import RedisBus
from galactus.types import RunFailed, RunId

pytestmark = pytest.mark.integration


def test_real_redis_stream_replay():
    from contextlib import contextmanager

    @contextmanager
    def redis_url():
        configured = os.environ.get("GALACTUS_REDIS_URL")
        if configured is not None:
            yield configured
        else:
            if os.environ.get("GALACTUS_TEST_CONTAINERS") != "1":
                pytest.skip(
                    "set GALACTUS_REDIS_URL or GALACTUS_TEST_CONTAINERS=1 for real Redis"
                )
            from testcontainers.redis import RedisContainer

            with RedisContainer("redis:7.4.2-alpine") as container:
                yield f"redis://{container.get_container_host_ip()}:{container.get_exposed_port(6379)}"

    with redis_url() as url:
        event = RunFailed(run_id=RunId("r"), stage="s", message="sample failure")
        import uuid

        stream = "galactus-test-" + uuid.uuid4().hex
        with (
            RedisBus(url, stream=stream) as producer,
            RedisBus(url, stream=stream) as consumer,
        ):
            assert consumer.recv_timeout(0) is None
            producer.send(event)
            assert consumer.recv_timeout(1) == event
            producer.send(event)
            assert consumer.recv() == event
        with RedisBus(url, stream=stream) as replay:
            assert replay.recv() == event
