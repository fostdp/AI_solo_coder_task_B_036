class FatiguePredictor {
    constructor() {
        this.api = window.api;
        this.historicalDamageData = new Map();
        this.currentTurbine = 'WT001';
        this.currentBlade = 'A';
    }

    async predictBladeLife(turbineId, bladeId, section = 'root') {
        try {
            const endpoint = `/api/advanced/fatigue/predict/${turbineId}/${bladeId}/${section}`;
            const data = await this.api.get(endpoint);
            
            if (data && data.cumulative_damage !== undefined) {
                this.cacheDamageData(turbineId, bladeId, section, data);
            }
            
            return data;
        } catch (error) {
            console.error('预测叶片寿命失败:', error);
            return this.getCachedData(turbineId, bladeId, section) || null;
        }
    }

    async getFatigueHistory(turbineId, bladeId, section, hours = 168) {
        try {
            const endpoint = `/api/advanced/fatigue/history/${turbineId}/${bladeId}/${section}?hours=${hours}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取疲劳历史失败:', error);
            return this.generateSimulatedHistory(turbineId, bladeId, section, hours);
        }
    }

    async getHighFatigueSections(turbineId, bladeId) {
        try {
            const endpoint = `/api/advanced/fatigue/high-fatigue-sections/${turbineId}/${bladeId}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取高疲劳截面失败:', error);
            return this.generateSimulatedHighFatigueSections(turbineId, bladeId);
        }
    }

    async getTurbineFatigueSummary(turbineId) {
        const blades = ['A', 'B', 'C'];
        const results = [];
        
        for (const blade of blades) {
            const prediction = await this.predictBladeLife(turbineId, blade, 'root');
            if (prediction) {
                results.push({
                    turbineId,
                    bladeId: blade,
                    cumulativeDamage: prediction.cumulative_damage,
                    remainingLifeHours: prediction.remaining_life_hours,
                    fatigueLevel: prediction.fatigue_level,
                    critical: prediction.cumulative_damage > 0.8
                });
            }
        }
        
        return results;
    }

    async getFatigueHeatmap(turbineId, bladeId) {
        try {
            const endpoint = `/api/advanced/fatigue/heatmap/${turbineId}/${bladeId}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取疲劳热图数据失败:', error);
            return this.generateSimulatedHeatmap();
        }
    }

    cacheDamageData(turbineId, bladeId, section, data) {
        const key = `${turbineId}:${bladeId}:${section}`;
        if (!this.historicalDamageData.has(key)) {
            this.historicalDamageData.set(key, []);
        }
        
        const history = this.historicalDamageData.get(key);
        history.push({
            timestamp: new Date().toISOString(),
            cumulative_damage: data.cumulative_damage,
            remaining_life_hours: data.remaining_life_hours
        });
        
        if (history.length > 1000) {
            history.shift();
        }
    }

    getCachedData(turbineId, bladeId, section) {
        const key = `${turbineId}:${bladeId}:${section}`;
        const history = this.historicalDamageData.get(key);
        if (history && history.length > 0) {
            return history[history.length - 1];
        }
        return null;
    }

    getDamageTrend(turbineId, bladeId, section, points = 50) {
        const key = `${turbineId}:${bladeId}:${section}`;
        const history = this.historicalDamageData.get(key) || [];
        
        if (history.length < 2) {
            return this.generateSimulatedTrend(points);
        }
        
        const startIdx = Math.max(0, history.length - points);
        return history.slice(startIdx);
    }

    renderFatiguePredictionCard(data, containerId) {
        const container = document.getElementById(containerId);
        if (!container || !data) return;

        const level = AdvancedFeaturesUtils.formatFatigueLevel(data.fatigue_level);
        const remainingPct = AdvancedFeaturesUtils.calculateRemainingLifePercentage(
            data.cumulative_damage, 
            data.critical_threshold || 0.8
        );
        const remainingYears = AdvancedFeaturesUtils.formatHoursToYears(data.remaining_life_hours);

        container.innerHTML = `
            <div class="fatigue-card">
                <div class="card-header">
                    <h3>疲劳寿命预测</h3>
                    <span class="badge" style="background-color: ${level.color}">${level.text}</span>
                </div>
                <div class="card-body">
                    <div class="fatigue-gauges">
                        ${AdvancedFeaturesUtils.generateGaugeSVG(
                            data.cumulative_damage, 
                            1.0, 
                            data.critical_threshold || 0.8, 
                            '累积损伤D', 
                            ''
                        )}
                        ${AdvancedFeaturesUtils.generateGaugeSVG(
                            remainingPct, 
                            100, 
                            20, 
                            '剩余寿命', 
                            '%'
                        )}
                    </div>
                    <div class="fatigue-details">
                        <div class="detail-row">
                            <span>设计寿命:</span>
                            <span>${data.design_life_hours ? data.design_life_hours.toLocaleString() : '--'} 小时</span>
                        </div>
                        <div class="detail-row">
                            <span>剩余寿命:</span>
                            <span class="${remainingPct < 20 ? 'text-warning' : ''}">
                                ${data.remaining_life_hours ? data.remaining_life_hours.toLocaleString() : '--'} 小时
                                (${remainingYears} 年)
                            </span>
                        </div>
                        <div class="detail-row">
                            <span>雨流循环次数:</span>
                            <span>${data.rainflow_cycles ? data.rainflow_cycles.toLocaleString() : '--'}</span>
                        </div>
                        <div class="detail-row">
                            <span>计算时间:</span>
                            <span>${AdvancedFeaturesUtils.formatTimestamp(data.timestamp)}</span>
                        </div>
                        ${data.data_quality_report ? this.renderDataQualityReport(data.data_quality_report) : ''}
                    </div>
                    ${data.cumulative_damage > (data.critical_threshold || 0.8) ? 
                        '<div class="alert alert-danger">⚠️ 关键区域已超过临界阈值，建议立即安排检修</div>' : ''}
                </div>
            </div>
        `;
    }

    renderDataQualityReport(report) {
        if (!report) return '';
        
        let statusClass = 'text-success';
        let statusText = '良好';
        
        if (report.quality_score < 0.6) {
            statusClass = 'text-danger';
            statusText = '差';
        } else if (report.quality_score < 0.8) {
            statusClass = 'text-warning';
            statusText = '一般';
        }
        
        return `
            <div class="data-quality-report">
                <h4>数据质量报告</h4>
                <div class="quality-score ${statusClass}">
                    质量评分: ${(report.quality_score * 100).toFixed(1)}% - ${statusText}
                </div>
                <div class="quality-details">
                    <span>异常值: ${report.outliers_detected || 0}</span>
                    <span>数据缺口: ${report.gaps_detected || 0} 处</span>
                    <span>插补数据: ${report.interpolated_points || 0} 点</span>
                </div>
                ${report.quality_issues && report.quality_issues.length > 0 ? `
                    <div class="quality-warnings">
                        ${report.quality_issues.map(issue => 
                            `<div class="warning-item">⚠️ ${issue}</div>`
                        ).join('')}
                    </div>
                ` : ''}
            </div>
        `;
    }

    renderFatigueTrendChart(trendData, containerId) {
        const container = document.getElementById(containerId);
        if (!container) return;

        const damageValues = trendData.map(d => d.cumulative_damage);
        const maxDamage = Math.max(...damageValues, 0.8);

        container.innerHTML = `
            <div class="trend-chart">
                <h4>累积损伤趋势</h4>
                <canvas id="fatigueTrendCanvas" width="600" height="200"></canvas>
                <div class="trend-info">
                    <span>数据点: ${trendData.length}</span>
                    <span>最新D值: ${trendData.length > 0 ? trendData[trendData.length - 1].cumulative_damage.toFixed(4) : '--'}</span>
                    <span>最大值: ${maxDamage.toFixed(4)}</span>
                </div>
            </div>
        `;

        this.drawTrendChart(trendData, 'fatigueTrendCanvas', maxDamage);
    }

    drawTrendChart(data, canvasId, maxValue) {
        const canvas = document.getElementById(canvasId);
        if (!canvas) return;

        const ctx = canvas.getContext('2d');
        const width = canvas.width;
        const height = canvas.height;
        const padding = { top: 20, right: 20, bottom: 30, left: 50 };

        ctx.clearRect(0, 0, width, height);

        const chartWidth = width - padding.left - padding.right;
        const chartHeight = height - padding.top - padding.bottom;

        ctx.strokeStyle = '#333';
        ctx.lineWidth = 0.5;
        for (let i = 0; i <= 4; i++) {
            const y = padding.top + (chartHeight / 4) * i;
            ctx.beginPath();
            ctx.moveTo(padding.left, y);
            ctx.lineTo(width - padding.right, y);
            ctx.stroke();
            
            const value = (maxValue / 4) * (4 - i);
            ctx.fillStyle = '#888';
            ctx.font = '12px Arial';
            ctx.textAlign = 'right';
            ctx.fillText(value.toFixed(2), padding.left - 5, y + 4);
        }

        if (data.length < 2) return;

        ctx.beginPath();
        ctx.strokeStyle = '#00d4ff';
        ctx.lineWidth = 2;

        data.forEach((point, i) => {
            const x = padding.left + (chartWidth / (data.length - 1)) * i;
            const y = padding.top + chartHeight - (point.cumulative_damage / maxValue) * chartHeight;
            
            if (i === 0) {
                ctx.moveTo(x, y);
            } else {
                ctx.lineTo(x, y);
            }
        });

        ctx.stroke();

        const criticalY = padding.top + chartHeight - (0.8 / maxValue) * chartHeight;
        ctx.strokeStyle = '#ff3366';
        ctx.lineWidth = 1;
        ctx.setLineDash([5, 5]);
        ctx.beginPath();
        ctx.moveTo(padding.left, criticalY);
        ctx.lineTo(width - padding.right, criticalY);
        ctx.stroke();
        ctx.setLineDash([]);

        ctx.fillStyle = '#ff3366';
        ctx.font = '11px Arial';
        ctx.textAlign = 'left';
        ctx.fillText('临界阈值 0.8', width - padding.right - 80, criticalY - 5);
    }

    generateSimulatedHistory(turbineId, bladeId, section, hours) {
        const data = [];
        const now = Date.now();
        let damage = 0.4 + Math.random() * 0.2;
        
        for (let i = hours; i >= 0; i -= 6) {
            damage += (Math.random() * 0.0001 - 0.00002);
            damage = Math.max(0, Math.min(1.2, damage));
            
            data.push({
                timestamp: new Date(now - i * 3600000).toISOString(),
                cumulative_damage: damage,
                remaining_life_hours: Math.max(0, 120000 * (1 - damage))
            });
        }
        
        return data;
    }

    generateSimulatedHighFatigueSections(turbineId, bladeId) {
        return [
            { section: 'root', position: 0.5, cumulative_damage: 0.75, risk_level: 'warning' },
            { section: 'mid', position: 10.0, cumulative_damage: 0.45, risk_level: 'attention' },
            { section: 'tip', position: 20.0, cumulative_damage: 0.30, risk_level: 'normal' }
        ];
    }

    generateSimulatedHeatmap() {
        const heatmap = [];
        for (let i = 0; i < 10; i++) {
            for (let j = 0; j < 5; j++) {
                heatmap.push({
                    x: i * 2,
                    y: j * 2,
                    damage: 0.1 + Math.random() * 0.8,
                    stress: 30 + Math.random() * 50
                });
            }
        }
        return heatmap;
    }

    generateSimulatedTrend(points) {
        const trend = [];
        const now = Date.now();
        let damage = 0.5;
        
        for (let i = 0; i < points; i++) {
            damage += (Math.random() * 0.002 - 0.0005);
            damage = Math.max(0, Math.min(1.0, damage));
            
            trend.push({
                timestamp: new Date(now - (points - i) * 3600000).toISOString(),
                cumulative_damage: damage,
                remaining_life_hours: Math.max(0, 120000 * (1 - damage))
            });
        }
        
        return trend;
    }

    setCurrentTurbine(turbineId) {
        this.currentTurbine = turbineId;
    }

    setCurrentBlade(bladeId) {
        this.currentBlade = bladeId;
    }
}

window.fatiguePredictor = new FatiguePredictor();
