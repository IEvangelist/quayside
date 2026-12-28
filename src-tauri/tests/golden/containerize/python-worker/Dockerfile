# Quayside wrote this Dockerfile for a Python 3.13 app. Change anything you like.

# Dependencies install into a virtual environment in their own stage.
FROM python:3.13-slim AS build
WORKDIR /app
ENV POETRY_VIRTUALENVS_CREATE=false VIRTUAL_ENV=/opt/venv PATH="/opt/venv/bin:$PATH"
RUN --mount=type=cache,target=/root/.cache/pip \
    python -m venv /opt/venv \
    && python -m venv /opt/poetry \
    && /opt/poetry/bin/pip install poetry
COPY pyproject.toml poetry.lock ./
RUN --mount=type=cache,target=/root/.cache/pypoetry \
    /opt/poetry/bin/poetry install --no-root --only main --no-interaction

FROM python:3.13-slim
WORKDIR /app
ENV PATH="/opt/venv/bin:$PATH" PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
RUN useradd --create-home --uid 10001 app
COPY --from=build /opt/venv /opt/venv
COPY . .
USER app
CMD ["python", "main.py"]
