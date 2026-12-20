# Graph simulada (tarefa 1.4 do plano do OneDrive): só precisa do Python do Debian.
FROM debian:trixie
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3 \
 && rm -rf /var/lib/apt/lists/*
COPY graph_mock.py /usr/local/bin/graph_mock.py
EXPOSE 8181
ENTRYPOINT ["python3", "/usr/local/bin/graph_mock.py"]
