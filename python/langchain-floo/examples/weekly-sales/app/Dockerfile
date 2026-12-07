FROM python:3.13-slim
WORKDIR /app
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
COPY report.py report.html sales.csv ./
CMD ["gunicorn", "--bind", "0.0.0.0:8000", "report:web"]
