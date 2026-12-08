FROM python:3.12-slim

ENV PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1

WORKDIR /app

COPY requirements.txt ./
RUN pip install --no-cache-dir -r requirements.txt

COPY . .

# run_ws:app is the WebSocket topic bus; docker-compose.yml sets the command.
EXPOSE 3000

CMD ["uvicorn", "run_ws:app", "--host", "0.0.0.0", "--port", "3000"]
